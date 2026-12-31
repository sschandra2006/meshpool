use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use clap::{Parser, Subcommand};
use mesh_core::{
    recommend_frontier_model, ApproveJoinRequest, ClaimTaskRequest, ClaimTaskResponse,
    CompleteTaskRequest, CreateInviteRequest, CreatePoolRequest, DeviceKind, FailTaskRequest,
    Guardrails, HeartbeatRequest, JobRequirements, JoinRequestPayload, NetMetrics, NodeCard,
    NodeIdentity, NodeRole, NodeStatus, RunnerKind, SignedCapabilityToken, SplitPolicy,
    SubmitJobRequest, VaultShardRecord,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use mesh_blob::{vault_encrypt_and_shard, vault_reconstruct_and_decrypt};
use mesh_guard::{probe_gpu_metrics, probe_idle_secs, probe_power_status, profile_hardware, AuditLog, GuardEngine, HostTelemetry};
use mesh_runners::{dispatch_task, openai_v1_router, OpenAiProxyState};
use tokio::sync::RwLock;
use tower_http::cors::CorsLayer;
use tracing::{info, warn};

#[derive(Parser, Debug)]
#[command(name = "mesh-agent", about = "MeshPool cross-platform node agent & local /v1 endpoint")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Run the silent <10s hardware profiler and print tier + model recommendation.
    Profile {
        #[arg(long, default_value_t = 20_480)]
        ssd_quota_mb: u64,
    },
    /// Start the headless node daemon and local OpenAI-compatible http://localhost:8080/v1 server.
    Run {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long, default_value = "local-pool")]
        pool: String,
        #[arg(long, default_value = "home")]
        zone: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: String,
        #[arg(long, default_value_t = false)]
        lab_admin: bool,
        #[arg(long, default_value_t = false)]
        allow_active_desktop: bool,
        #[arg(long, default_value_t = 20_480)]
        ssd_quota_mb: u64,
        #[arg(long)]
        llama_url: Option<String>,
    },
    /// Create a new pool on the coordinator.
    CreatePool {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        name: String,
    },
    /// Create a short invite code for friends or lab PCs.
    Invite {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        pool: String,
        #[arg(long, default_value = "friend")]
        role: String,
    },
    /// Request to join a pool using an invite code.
    Join {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        code: String,
        #[arg(long, default_value = "home")]
        zone: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// Approve a pending join request.
    Approve {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        pool: String,
        #[arg(long)]
        request: String,
        #[arg(long, default_value = "friend")]
        role: String,
    },
    /// Submit a distributed batch job (blender, ffmpeg, wasm, vault).
    Submit {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        pool: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "blender")]
        runner: String,
        #[arg(long, default_value = "{\"frame_start\":1,\"frame_end\":40,\"chunk_size\":10,\"dry_run\":true}")]
        params: String,
    },
    /// Encrypt a file client-side (AES-256-GCM + Reed-Solomon k-of-n) and upload shards to coordinator.
    VaultPut {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        pool: String,
        #[arg(long)]
        file: String,
        #[arg(long, default_value_t = 3)]
        data_shards: usize,
        #[arg(long, default_value_t = 2)]
        parity_shards: usize,
    },
    /// Download surviving shards (even with offline nodes), reconstruct, and decrypt to output file.
    VaultGet {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        pool: String,
        #[arg(long)]
        object_id: String,
        #[arg(long)]
        key_hex: String,
        #[arg(long)]
        out: String,
    },
    /// Export pool audit log (csv or json).
    ExportAudit {
        #[arg(long, default_value = "http://127.0.0.1:9000")]
        coordinator: String,
        #[arg(long)]
        pool: String,
        #[arg(long, default_value = "csv")]
        format: String,
    },
    /// Generate safe, opt-in configuration snippets for optional Phase 4 add-ons
    /// (`wireguard`, `sunshine`, `usbip`). Never installs drivers or modifies system state.
    AddonConfig {
        #[arg(long)]
        kind: String,
        #[arg(long, default_value = "127.0.0.1")]
        peer_ip: String,
    },
}

fn data_dir() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("MeshPool");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn load_or_create_identity() -> anyhow::Result<NodeIdentity> {
    let key_path = data_dir().join("identity.key");
    if key_path.is_file() {
        let secret_hex = fs::read_to_string(&key_path)?;
        return Ok(NodeIdentity::from_secret_hex(&secret_hex)?);
    }
    let id = NodeIdentity::generate();
    fs::write(&key_path, id.secret_hex())?;
    Ok(id)
}

fn parse_role(s: &str) -> NodeRole {
    match s.to_ascii_lowercase().as_str() {
        "owner" => NodeRole::Owner,
        "contributor" => NodeRole::Contributor,
        "lab" => NodeRole::Lab,
        _ => NodeRole::Friend,
    }
}

fn parse_runner(s: &str) -> RunnerKind {
    match s.to_ascii_lowercase().as_str() {
        "llm_serve" | "llm" => RunnerKind::LlmServe,
        "ffmpeg" => RunnerKind::Ffmpeg,
        "wasm" => RunnerKind::Wasm,
        "vault" => RunnerKind::Vault,
        "train_diloco" => RunnerKind::TrainDiloco,
        "sccache" => RunnerKind::Sccache,
        "docker" => RunnerKind::Docker,
        _ => RunnerKind::Blender,
    }
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
struct TelemetryOverride {
    pub on_ac_power: Option<bool>,
    pub battery_pct: Option<u8>,
}

#[derive(Clone)]
struct LocalAgentState {
    node_card: Arc<RwLock<NodeCard>>,
    pool_nodes: Arc<RwLock<Vec<NodeCard>>>,
    guard: GuardEngine,
    audit: AuditLog,
    coordinator: Arc<RwLock<String>>,
    pool_id: Arc<RwLock<String>>,
    active_role: Arc<RwLock<String>>,
    pending_request_id: Arc<RwLock<Option<String>>>,
    telemetry_override: Arc<RwLock<TelemetryOverride>>,
    dynamic_pause_reason: Arc<RwLock<Option<String>>>,
}

#[derive(serde::Deserialize)]
struct RoleSwitchPayload {
    role: String,
}

#[derive(serde::Deserialize)]
struct PairJoinPayload {
    coordinator: Option<String>,
    code: String,
    zone: Option<String>,
    name: Option<String>,
}

fn read_live_telemetry(ram_free_mb: u64, ov: &TelemetryOverride) -> HostTelemetry {
    let (real_ac, real_pct) = probe_power_status();
    let idle_secs = probe_idle_secs();
    let (temp_c, gpu_pct) = probe_gpu_metrics().unwrap_or((45.0, 5.0));
    HostTelemetry {
        on_ac_power: ov.on_ac_power.unwrap_or(real_ac),
        battery_pct: ov.battery_pct.unwrap_or(real_pct),
        idle_secs,
        temp_c,
        gpu_pct,
        ram_free_mb,
        ..Default::default()
    }
}

async fn local_status(State(state): State<LocalAgentState>) -> impl IntoResponse {
    let card = state.node_card.read().await.clone();
    let pool_nodes = state.pool_nodes.read().await.clone();
    let rec = recommend_frontier_model(&pool_nodes);
    let events = state.audit.recent(25);
    let ov = state.telemetry_override.read().await.clone();
    let telemetry = read_live_telemetry(card.caps.ram_free_mb, &ov);
    let coord = state.coordinator.read().await.clone();
    let pool_id = state.pool_id.read().await.clone();
    let active_role = state.active_role.read().await.clone();
    let pending_req = state.pending_request_id.read().await.clone();
    let pause_reason = state.dynamic_pause_reason.read().await.clone();
    Json(serde_json::json!({
        "node": card,
        "tier": card.tier().label(),
        "guardrails": state.guard.guardrails(),
        "telemetry": telemetry,
        "dynamic_pause_reason": pause_reason,
        "coordinator": coord,
        "pool_id": pool_id,
        "active_role": active_role,
        "pending_request_id": pending_req,
        "recommendation": rec,
        "recent_audit": events,
    }))
}

async fn local_set_role(
    State(state): State<LocalAgentState>,
    Json(req): Json<RoleSwitchPayload>,
) -> impl IntoResponse {
    let normalized = match req.role.to_ascii_lowercase().as_str() {
        "owner" => "owner",
        "helper" | "friend" | "lab" => "helper",
        _ => "both",
    };
    *state.active_role.write().await = normalized.to_string();
    let mut c = state.node_card.write().await;
    c.role = if normalized == "owner" { NodeRole::Owner } else { NodeRole::Friend };
    Json(serde_json::json!({ "active_role": normalized }))
}

async fn local_pair_join(
    State(state): State<LocalAgentState>,
    Json(req): Json<PairJoinPayload>,
) -> impl IntoResponse {
    let coord = req
        .coordinator
        .unwrap_or_else(|| "http://127.0.0.1:9000".to_string())
        .trim_end_matches('/')
        .to_string();
    let mut card = state.node_card.read().await.clone();
    if let Some(z) = req.zone { if !z.trim().is_empty() { card.zone_id = z.trim().to_string(); } }
    if let Some(n) = req.name { if !n.trim().is_empty() { card.display_name = n.trim().to_string(); } }
    card.status = NodeStatus::Pending;

    let http = reqwest::Client::new();
    match http
        .post(format!("{coord}/api/join"))
        .json(&JoinRequestPayload {
            invite_code: req.code.trim().to_string(),
            node_card: card.clone(),
        })
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let body: serde_json::Value = resp.json().await.unwrap_or_default();
            let rid = body["request_id"].as_str().map(str::to_string);
            let pid = body["pool_id"].as_str().unwrap_or("local-pool").to_string();
            *state.coordinator.write().await = coord;
            *state.pool_id.write().await = pid.clone();
            *state.pending_request_id.write().await = rid.clone();
            *state.active_role.write().await = "helper".to_string();
            {
                let mut c = state.node_card.write().await;
                c.pool_id = pid.clone();
                c.status = NodeStatus::Pending;
            }
            Json(serde_json::json!({ "ok": true, "request_id": rid, "pool_id": pid, "status": "pending" }))
        }
        Ok(resp) => {
            let msg = resp.text().await.unwrap_or_else(|_| "join rejected".to_string());
            Json(serde_json::json!({ "ok": false, "error": msg }))
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn local_reject_stop(State(state): State<LocalAgentState>) -> impl IntoResponse {
    state.guard.trigger_kill_switch();
    *state.pending_request_id.write().await = None;
    *state.active_role.write().await = "owner".to_string();
    *state.dynamic_pause_reason.write().await = Some("Stopped / rejected by device owner".to_string());
    {
        let mut c = state.node_card.write().await;
        c.guardrails.snoozed = true;
        c.status = NodeStatus::Snoozed;
    }
    Json(serde_json::json!({ "status": "stopped", "preempted": true }))
}

async fn local_telemetry_override(
    State(state): State<LocalAgentState>,
    Json(ov): Json<TelemetryOverride>,
) -> impl IntoResponse {
    *state.telemetry_override.write().await = ov.clone();
    Json(serde_json::json!({ "ok": true, "override": ov }))
}

async fn local_snooze(State(state): State<LocalAgentState>) -> impl IntoResponse {
    state.guard.trigger_kill_switch();
    {
        let mut c = state.node_card.write().await;
        c.guardrails.snoozed = true;
        c.status = NodeStatus::Snoozed;
        let _ = state.audit.record(
            &c.pool_id,
            &c.node_id,
            "local-owner",
            "guard.kill_switch",
            "Instant local snooze / kill switch triggered",
            None,
            None,
            None,
            None,
            None,
        );
    }
    Json(serde_json::json!({ "status": "snoozed", "preempted": true }))
}

async fn local_resume(State(state): State<LocalAgentState>) -> impl IntoResponse {
    state.guard.resume();
    {
        let mut c = state.node_card.write().await;
        c.guardrails.snoozed = false;
        c.status = NodeStatus::Online;
        let _ = state.audit.record(
            &c.pool_id,
            &c.node_id,
            "local-owner",
            "guard.resume",
            "Local owner resumed node participation",
            None,
            None,
            None,
            None,
            None,
        );
    }
    Json(serde_json::json!({ "status": "online" }))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "mesh_agent=info,info".into()),
        )
        .init();

    let cli = Cli::parse();
    let identity = load_or_create_identity()?;
    let client = reqwest::Client::new();

    match cli.command {
        Commands::Profile { ssd_quota_mb } => {
            let (caps, elapsed_ms) = profile_hardware(ssd_quota_mb, false);
            let card = NodeCard {
                node_id: identity.node_id(),
                display_name: hostname_fallback(),
                pool_id: "unassigned".to_string(),
                role: NodeRole::Friend,
                device_kind: DeviceKind::Laptop,
                zone_id: "local".to_string(),
                status: NodeStatus::Online,
                last_seen: Utc::now(),
                caps,
                guardrails: Guardrails::default(),
                net: NetMetrics::default(),
                endpoint: None,
            };
            let rec = recommend_frontier_model(std::slice::from_ref(&card));
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "profile_duration_ms": elapsed_ms,
                    "tier": card.tier().label(),
                    "node_card": card,
                    "single_node_recommendation": rec.recommended.display_name,
                }))?
            );
        }

        Commands::CreatePool { coordinator, name } => {
            let resp = client
                .post(format!("{}/api/pools", coordinator.trim_end_matches('/')))
                .json(&CreatePoolRequest {
                    name,
                    owner_node_id: identity.node_id(),
                    owner_display_name: Some(hostname_fallback()),
                })
                .send()
                .await?
                .text()
                .await?;
            println!("{resp}");
        }

        Commands::Invite { coordinator, pool, role } => {
            let resp = client
                .post(format!(
                    "{}/api/pools/{pool}/invites",
                    coordinator.trim_end_matches('/')
                ))
                .json(&CreateInviteRequest {
                    ttl_minutes: Some(1440),
                    default_role: Some(parse_role(&role)),
                    max_uses: Some(25),
                })
                .send()
                .await?
                .text()
                .await?;
            println!("{resp}");
        }

        Commands::Join { coordinator, code, zone, name } => {
            let (caps, _) = profile_hardware(20_480, false);
            let card = NodeCard {
                node_id: identity.node_id(),
                display_name: name.unwrap_or_else(hostname_fallback),
                pool_id: String::new(),
                role: NodeRole::Friend,
                device_kind: DeviceKind::Laptop,
                zone_id: zone,
                status: NodeStatus::Pending,
                last_seen: Utc::now(),
                caps,
                guardrails: Guardrails::default(),
                net: NetMetrics::default(),
                endpoint: None,
            };
            let resp = client
                .post(format!("{}/api/join", coordinator.trim_end_matches('/')))
                .json(&JoinRequestPayload {
                    invite_code: code,
                    node_card: card,
                })
                .send()
                .await?
                .text()
                .await?;
            println!("{resp}");
        }

        Commands::Approve { coordinator, pool, request, role } => {
            let resp = client
                .post(format!(
                    "{}/api/pools/{pool}/requests/{request}/approve",
                    coordinator.trim_end_matches('/')
                ))
                .json(&ApproveJoinRequest {
                    role: parse_role(&role),
                    approver_node_id: identity.node_id(),
                })
                .send()
                .await?
                .text()
                .await?;
            println!("{resp}");
        }

        Commands::Submit { coordinator, pool, title, runner, params } => {
            let parsed_params: serde_json::Value = serde_json::from_str(&params)?;
            let resp = client
                .post(format!("{}/api/jobs", coordinator.trim_end_matches('/')))
                .json(&SubmitJobRequest {
                    title,
                    owner_id: identity.node_id(),
                    pool_id: pool,
                    runner: parse_runner(&runner),
                    model_id: None,
                    input_hashes: vec![],
                    params: parsed_params,
                    requirements: JobRequirements::default(),
                    priority: 1,
                    split_policy: SplitPolicy::Auto,
                })
                .send()
                .await?
                .text()
                .await?;
            println!("{resp}");
        }

        Commands::VaultPut { coordinator, pool, file, data_shards, parity_shards } => {
            let plaintext = fs::read(&file)?;
            let mut key = [0u8; 32];
            let id_hash = blake3::hash(identity.secret_hex().as_bytes());
            key.copy_from_slice(id_hash.as_bytes());
            let bundle = vault_encrypt_and_shard(&key, &plaintext, data_shards, parity_shards)?;
            let base = coordinator.trim_end_matches('/');
            let mut shard_hashes = Vec::new();
            for s in &bundle.shards {
                let h = blake3::hash(s).to_hex().to_string();
                let res = client.put(format!("{base}/api/blobs/{h}")).body(s.clone()).send().await?;
                if !res.status().is_success() {
                    anyhow::bail!("failed uploading shard {h}: {}", res.status());
                }
                shard_hashes.push(h);
            }
            let rec = VaultShardRecord {
                object_id: uuid::Uuid::new_v4().to_string(),
                pool_id: pool,
                owner_node_id: identity.node_id(),
                nonce_b64: B64.encode(bundle.nonce),
                original_ciphertext_len: bundle.original_ciphertext_len,
                erasure_k: bundle.erasure.k,
                erasure_n: bundle.erasure.n,
                shard_hashes,
                created_at: Utc::now(),
            };
            client.post(format!("{base}/api/vault/objects")).json(&rec).send().await?.error_for_status()?;
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                "object_id": rec.object_id,
                "key_hex_keep_secret": hex::encode(key),
                "erasure": format!("{}-of-{}", rec.erasure_k, rec.erasure_n),
                "shards_uploaded": rec.shard_hashes.len(),
            }))?);
        }

        Commands::VaultGet { coordinator, pool, object_id, key_hex, out } => {
            let key_bytes: [u8; 32] = hex::decode(key_hex.trim())?.try_into().map_err(|_| anyhow::anyhow!("key_hex must be 32 bytes"))?;
            let base = coordinator.trim_end_matches('/');
            let pools: Vec<VaultShardRecord> = client.get(format!("{base}/api/pools/{pool}/vault/objects")).send().await?.json().await.unwrap_or_default();
            let rec = pools.into_iter().find(|r| r.object_id == object_id).ok_or_else(|| anyhow::anyhow!("vault object not found"))?;
            let nonce: [u8; 12] = B64.decode(&rec.nonce_b64)?.try_into().map_err(|_| anyhow::anyhow!("invalid nonce"))?;
            let mut maybe_shards = Vec::new();
            for h in &rec.shard_hashes {
                match client.get(format!("{base}/api/blobs/{h}")).send().await {
                    Ok(r) if r.status().is_success() => maybe_shards.push(Some(r.bytes().await?.to_vec())),
                    _ => maybe_shards.push(None),
                }
            }
            let plaintext = vault_reconstruct_and_decrypt(
                &key_bytes,
                &nonce,
                rec.original_ciphertext_len,
                &mesh_core::ErasureConfig { k: rec.erasure_k, n: rec.erasure_n },
                maybe_shards,
            )?;
            fs::write(&out, &plaintext)?;
            println!("Reconstructed & decrypted {} bytes -> {out}", plaintext.len());
        }

        Commands::ExportAudit { coordinator, pool, format } => {
            let text = client
                .get(format!("{}/api/pools/{pool}/audit/export?format={format}", coordinator.trim_end_matches('/')))
                .send()
                .await?
                .text()
                .await?;
            println!("{text}");
        }

        Commands::AddonConfig { kind, peer_ip } => {
            match kind.to_ascii_lowercase().as_str() {
                "wireguard" => {
                    println!(
                        "[Interface]\n# Optional MeshPool WireGuard Exit-Node Template (review before applying)\nPrivateKey = <GENERATE_WITH_wg_genkey>\nAddress = 10.77.0.2/32\nDNS = 1.1.1.1\n\n[Peer]\nPublicKey = <EXIT_NODE_PUBLIC_KEY>\nEndpoint = {peer_ip}:51820\nAllowedIPs = 0.0.0.0/0, ::/0\nPersistentKeepalive = 25"
                    );
                }
                "sunshine" => {
                    println!(
                        "# Optional Sunshine/Moonlight Remote Desktop / GPU Rig Streaming\n# 1. Install Sunshine on the Tier 3 GPU rig (bind to LAN or Tailscale only)\n# 2. Pair Moonlight client from laptop/phone to: {peer_ip}\n# 3. Recommended MeshPool guardrail: pause batch/LLM jobs while streaming session is active\nsunshine_port_base = 47984\nencoder = nvenc\nfps = 60\nbitrate_kbps = 15000"
                    );
                }
                "usbip" => {
                    println!(
                        "# Optional USB/IP Device Sharing (explicit owner opt-in only)\n# Host (Windows usbipd-win): usbipd list && usbipd bind --busid <BUSID>\n# Linux client:              sudo usbip attach -r {peer_ip} -b <BUSID>"
                    );
                }
                other => {
                    anyhow::bail!("unknown addon kind '{other}' (supported: wireguard, sunshine, usbip)");
                }
            }
        }

        Commands::Run {
            coordinator,
            pool,
            zone,
            name,
            listen,
            lab_admin,
            allow_active_desktop,
            ssd_quota_mb,
            llama_url,
        } => {
            let (caps, profile_ms) = profile_hardware(ssd_quota_mb, false);
            let mut guardrails = if lab_admin {
                Guardrails::lab_admin_default()
            } else {
                Guardrails::default()
            };
            if allow_active_desktop {
                guardrails.idle_only = false;
                guardrails.ac_only = false;
                guardrails.schedule_window = None;
            }
            let card = NodeCard {
                node_id: identity.node_id(),
                display_name: name.unwrap_or_else(hostname_fallback),
                pool_id: pool.clone(),
                role: if lab_admin { NodeRole::Lab } else { NodeRole::Owner },
                device_kind: if lab_admin { DeviceKind::LabPc } else { DeviceKind::Laptop },
                zone_id: zone,
                status: NodeStatus::Online,
                last_seen: Utc::now(),
                caps,
                guardrails: guardrails.clone(),
                net: NetMetrics::default(),
                endpoint: Some(listen.clone()),
            };
            info!(
                "Profiled hardware in {profile_ms}ms: {} | {} | RAM free {} MB | VRAM free {} MB",
                card.tier().label(),
                card.caps.gpu_name,
                card.caps.ram_free_mb,
                card.caps.vram_free_mb
            );

            let guard = GuardEngine::new(guardrails);
            let audit = AuditLog::open(data_dir().join("audit.jsonl"))?;
            let node_card = Arc::new(RwLock::new(card.clone()));
            let pool_nodes = Arc::new(RwLock::new(vec![card.clone()]));
            let coord_base = coordinator.trim_end_matches('/').to_string();
            let shared_coord = Arc::new(RwLock::new(coord_base.clone()));
            let shared_pool = Arc::new(RwLock::new(pool.clone()));
            let shared_role = Arc::new(RwLock::new("both".to_string()));
            let shared_pending: Arc<RwLock<Option<String>>> = Arc::new(RwLock::new(None));
            let shared_ov = Arc::new(RwLock::new(TelemetryOverride { on_ac_power: None, battery_pct: None }));
            let shared_pause_reason: Arc<RwLock<Option<String>>> = Arc::new(RwLock::new(None));

            let local_state = LocalAgentState {
                node_card: node_card.clone(),
                pool_nodes: pool_nodes.clone(),
                guard: guard.clone(),
                audit: audit.clone(),
                coordinator: shared_coord.clone(),
                pool_id: shared_pool.clone(),
                active_role: shared_role.clone(),
                pending_request_id: shared_pending.clone(),
                telemetry_override: shared_ov.clone(),
                dynamic_pause_reason: shared_pause_reason.clone(),
            };

            // Background heartbeat + dynamic guardrail pause/resume + task claim worker loop.
            let worker_card = node_card.clone();
            let worker_nodes = pool_nodes.clone();
            let worker_guard = guard.clone();
            let worker_audit = audit.clone();
            let worker_coord_lock = shared_coord.clone();
            let worker_pool_lock = shared_pool.clone();
            let worker_role_lock = shared_role.clone();
            let worker_ov_lock = shared_ov.clone();
            let worker_pause_lock = shared_pause_reason.clone();
            let worker_node_id = identity.node_id();
            tokio::spawn(async move {
                let http = reqwest::Client::new();
                let mut tick = tokio::time::interval(Duration::from_secs(2));
                loop {
                    tick.tick().await;
                    let worker_coord = worker_coord_lock.read().await.clone();
                    let worker_pool = worker_pool_lock.read().await.clone();
                    let worker_role = worker_role_lock.read().await.clone();
                    let ov = worker_ov_lock.read().await.clone();

                    let mut snap = worker_card.read().await.clone();
                    snap.pool_id = worker_pool.clone();
                    snap.guardrails = worker_guard.guardrails();
                    snap.last_seen = Utc::now();
                    let telemetry = read_live_telemetry(snap.caps.ram_free_mb, &ov);

                    let pre_check = worker_guard.evaluate(&telemetry, None);
                    if !pre_check.allowed {
                        snap.status = NodeStatus::Snoozed;
                        *worker_pause_lock.write().await = Some(pre_check.reason.clone());
                    } else {
                        snap.status = NodeStatus::Online;
                        *worker_pause_lock.write().await = None;
                    }

                    let _ = http
                        .post(format!("{worker_coord}/api/heartbeat"))
                        .json(&HeartbeatRequest { node_card: snap.clone() })
                        .send()
                        .await;

                    if let Ok(resp) = http
                        .get(format!("{worker_coord}/api/pools/{worker_pool}/nodes"))
                        .send()
                        .await
                    {
                        if let Ok(list) = resp.json::<Vec<NodeCard>>().await {
                            if !list.is_empty() {
                                *worker_nodes.write().await = list;
                            }
                        }
                    }

                    // Owner-only mode does not pull tasks meant for helpers.
                    if worker_role == "owner" || !pre_check.allowed {
                        continue;
                    }

                    let claim_res = http
                        .post(format!("{worker_coord}/api/tasks/claim"))
                        .json(&ClaimTaskRequest {
                            pool_id: worker_pool.clone(),
                            node_id: worker_node_id.clone(),
                        })
                        .send()
                        .await;
                    let Ok(resp) = claim_res else { continue };
                    let Ok(ClaimTaskResponse { task: Some(task) }) = resp.json().await else {
                        continue;
                    };

                    if let Some(raw_tok) = &task.capability_token {
                        match SignedCapabilityToken::decode(raw_tok).and_then(|t| {
                            t.verify_for(&worker_node_id, task.runner, None)
                        }) {
                            Ok(()) => {}
                            Err(e) => {
                                warn!("Rejected invalid capability token on {}: {e}", task.task_id);
                                let _ = http
                                    .post(format!("{worker_coord}/api/tasks/{}/fail", task.task_id))
                                    .json(&FailTaskRequest {
                                        node_id: worker_node_id.clone(),
                                        error: e.to_string(),
                                        retryable: false,
                                        paused_by_guardrail: false,
                                    })
                                    .send()
                                    .await;
                                continue;
                            }
                        }
                    }

                    let decision = worker_guard.evaluate(&telemetry, Some(task.runner));
                    if !decision.allowed {
                        let _ = http
                            .post(format!("{worker_coord}/api/tasks/{}/fail", task.task_id))
                            .json(&FailTaskRequest {
                                node_id: worker_node_id.clone(),
                                error: format!("paused_dynamic: {}", decision.reason),
                                retryable: true,
                                paused_by_guardrail: true,
                            })
                            .send()
                            .await;
                        continue;
                    }

                    info!("Executing {} task {}", task.runner.as_str(), task.task_id);
                    let cancel = worker_guard.task_cancellation_token();
                    // Live dynamic battery/power watcher during task execution
                    let watch_cancel = cancel.clone();
                    let watch_guard = worker_guard.clone();
                    let watch_ov = worker_ov_lock.clone();
                    let watch_pause = worker_pause_lock.clone();
                    let watch_ram = snap.caps.ram_free_mb;
                    let watch_runner = task.runner;
                    let watcher = tokio::spawn(async move {
                        let mut interval = tokio::time::interval(Duration::from_millis(250));
                        loop {
                            interval.tick().await;
                            if watch_cancel.is_cancelled() {
                                break;
                            }
                            let ov_now = watch_ov.read().await.clone();
                            let t_now = read_live_telemetry(watch_ram, &ov_now);
                            let dec = watch_guard.evaluate(&t_now, Some(watch_runner));
                            if !dec.allowed {
                                *watch_pause.write().await = Some(dec.reason);
                                watch_cancel.cancel();
                                break;
                            }
                        }
                    });

                    let run_res = dispatch_task(&task, worker_guard.guardrails().allow_docker, cancel).await;
                    watcher.abort();
                    match run_res {
                        Ok(outcome) => {
                            let _ = worker_audit.record(
                                &worker_pool,
                                &worker_node_id,
                                "coordinator",
                                "task.done",
                                outcome.log_tail,
                                Some(task.job_id.clone()),
                                Some(task.task_id.clone()),
                                Some(task.runner),
                                Some(outcome.metrics.duration_ms),
                                Some(outcome.metrics.bytes_up + outcome.metrics.bytes_down),
                            );
                            let _ = http
                                .post(format!("{worker_coord}/api/tasks/{}/complete", task.task_id))
                                .json(&CompleteTaskRequest {
                                    node_id: worker_node_id.clone(),
                                    output_hashes: outcome.output_hashes,
                                    metrics: outcome.metrics,
                                })
                                .send()
                                .await;
                        }
                        Err(e) => {
                            let is_guard_pause = matches!(e, mesh_core::MeshError::GuardrailBlocked(_));
                            warn!("Task {} paused/failed (guardrail={is_guard_pause}): {e}", task.task_id);
                            let _ = http
                                .post(format!("{worker_coord}/api/tasks/{}/fail", task.task_id))
                                .json(&FailTaskRequest {
                                    node_id: worker_node_id.clone(),
                                    error: e.to_string(),
                                    retryable: true,
                                    paused_by_guardrail: is_guard_pause,
                                })
                                .send()
                                .await;
                        }
                    }
                }
            });

            let openai_state = OpenAiProxyState {
                pool_nodes,
                upstream_llama_url: llama_url,
            };

            let app = Router::new()
                .route("/local/status", get(local_status))
                .route("/local/snooze", post(local_snooze))
                .route("/local/kill", post(local_snooze))
                .route("/local/resume", post(local_resume))
                .route("/local/role", post(local_set_role))
                .route("/local/pair-join", post(local_pair_join))
                .route("/local/reject", post(local_reject_stop))
                .route("/local/telemetry-override", post(local_telemetry_override))
                .with_state(local_state)
                .merge(openai_v1_router(openai_state))
                .layer(CorsLayer::permissive());

            let addr: SocketAddr = listen.parse()?;
            info!("mesh-agent local API listening on http://{addr} (OpenAI /v1 at http://{addr}/v1)");
            let listener = tokio::net::TcpListener::bind(addr).await?;
            axum::serve(listener, app).await?;
        }
    }

    Ok(())
}

fn hostname_fallback() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "meshpool-node".to_string())
}

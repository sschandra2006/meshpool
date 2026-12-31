use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use mesh_core::{
    generate_invite_code, recommend_frontier_model, ApproveJoinRequest, AuditEvent,
    BrowserWorkerRegisterRequest, BulkApproveRequest, ClaimTaskRequest, ClaimTaskResponse,
    CompleteTaskRequest, CreateInviteRequest, CreatePoolRequest, CreateTrainingRoundRequest,
    FailTaskRequest, GpuBackend, Guardrails, HardwareCaps, HeartbeatRequest, HeartbeatResponse,
    JobSpec, JobStatusResponse, JoinRequestPayload, JoinRequestRecord, NetMetrics, NodeCard,
    NodeIdentity, NodeRole, NodeStatus, PoolInvite, PoolPauseRequest, PoolSummary,
    PrefixCacheEntry, RunnerKind, SignedCapabilityToken, SubmitJobRequest,
    SubmitPseudoGradientRequest, TaskHeartbeatRequest, TaskLease, TaskStatus, TelemetrySummary,
    VaultShardRecord,
};
use mesh_net::RelayEnvelope;
use mesh_scheduler::{diloco_outer_step, plan_llm_layers, split_job_into_tasks};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use tokio::sync::{broadcast, mpsc, RwLock};
use tower_http::cors::CorsLayer;

pub type RelayTx = mpsc::UnboundedSender<String>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainingRoundState {
    pub round_id: String,
    pub pool_id: String,
    pub model_id: String,
    pub outer_step: u32,
    pub expected_workers: usize,
    pub outer_lr: f64,
    pub momentum: f64,
    pub weights: Vec<f64>,
    pub velocity: Vec<f64>,
    pub submitted_workers: Vec<String>,
    pub pending_grads: Vec<Vec<f64>>,
    pub status: String,
}

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub identity: Arc<NodeIdentity>,
    pub lease_ttl_secs: i64,
    pub node_stale_secs: i64,
    pub relay_peers: Arc<RwLock<HashMap<(String, String), RelayTx>>>,
    /// Real-time broadcast channel pushing coordinator events to connected UI dashboards.
    pub event_bus: broadcast::Sender<(String, String)>,
}

impl AppState {
    pub fn new(db: SqlitePool, lease_ttl_secs: i64, node_stale_secs: i64) -> Self {
        let (event_bus, _) = broadcast::channel(256);
        Self {
            db,
            identity: Arc::new(NodeIdentity::generate()),
            lease_ttl_secs,
            node_stale_secs,
            relay_peers: Arc::new(RwLock::new(HashMap::new())),
            event_bus,
        }
    }
}

pub async fn init_db(db_path: &str) -> anyhow::Result<SqlitePool> {
    let opts = if db_path == ":memory:" {
        SqliteConnectOptions::new().filename(":memory:")
    } else {
        SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
    };
    let max_conns = if db_path == ":memory:" { 1 } else { 8 };
    let pool = SqlitePoolOptions::new()
        .max_connections(max_conns)
        .connect_with(opts)
        .await?;

    let schema = r#"
    CREATE TABLE IF NOT EXISTS pools (
        pool_id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        owner_node_id TEXT NOT NULL,
        created_at TEXT NOT NULL,
        lab_admin_paused INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS invites (
        code TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        default_role TEXT NOT NULL,
        expires_at TEXT NOT NULL,
        max_uses INTEGER NOT NULL,
        used_count INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS join_requests (
        request_id TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        invite_code TEXT NOT NULL,
        node_id TEXT NOT NULL,
        display_name TEXT NOT NULL,
        zone_id TEXT NOT NULL,
        requested_at TEXT NOT NULL,
        status TEXT NOT NULL,
        assigned_role TEXT,
        node_card_json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS nodes (
        pool_id TEXT NOT NULL,
        node_id TEXT NOT NULL,
        role TEXT NOT NULL,
        status TEXT NOT NULL,
        zone_id TEXT NOT NULL,
        last_seen TEXT NOT NULL,
        node_card_json TEXT NOT NULL,
        PRIMARY KEY (pool_id, node_id)
    );
    CREATE TABLE IF NOT EXISTS jobs (
        job_id TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        owner_id TEXT NOT NULL,
        title TEXT NOT NULL,
        runner TEXT NOT NULL,
        status TEXT NOT NULL,
        created_at TEXT NOT NULL,
        job_spec_json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS tasks (
        task_id TEXT PRIMARY KEY,
        job_id TEXT NOT NULL,
        pool_id TEXT NOT NULL,
        node_id TEXT,
        runner TEXT NOT NULL,
        status TEXT NOT NULL,
        attempt INTEGER NOT NULL DEFAULT 0,
        max_attempts INTEGER NOT NULL DEFAULT 3,
        lease_expires_at TEXT,
        task_json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS audit_events (
        id TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        timestamp TEXT NOT NULL,
        event_json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS vault_objects (
        object_id TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        record_json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS prefix_cache (
        hash TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        entry_json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS blob_manifests (
        root_blake3 TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        manifest_json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS blobs (
        hash TEXT PRIMARY KEY,
        data BLOB NOT NULL
    );
    CREATE TABLE IF NOT EXISTS sccache_objects (
        cache_key TEXT PRIMARY KEY,
        data BLOB NOT NULL
    );
    CREATE TABLE IF NOT EXISTS training_rounds (
        round_id TEXT PRIMARY KEY,
        pool_id TEXT NOT NULL,
        round_json TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_tasks_pool_status ON tasks(pool_id, status);
    CREATE INDEX IF NOT EXISTS idx_tasks_job ON tasks(job_id);
    CREATE INDEX IF NOT EXISTS idx_nodes_pool ON nodes(pool_id);
    CREATE INDEX IF NOT EXISTS idx_audit_pool ON audit_events(pool_id, timestamp);
    "#;
    for stmt in schema.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        sqlx::query(stmt).execute(&pool).await?;
    }
    Ok(pool)
}

async fn write_audit(
    db: &SqlitePool,
    pool_id: &str,
    node_id: &str,
    actor_id: &str,
    action: &str,
    detail: impl Into<String>,
    job_id: Option<String>,
    task_id: Option<String>,
) {
    let event = AuditEvent {
        id: uuid::Uuid::new_v4().to_string(),
        timestamp: Utc::now(),
        pool_id: pool_id.to_string(),
        node_id: node_id.to_string(),
        actor_id: actor_id.to_string(),
        action: action.to_string(),
        job_id,
        task_id,
        runner: None,
        detail: detail.into(),
        duration_ms: None,
        bytes_transferred: None,
    };
    if let Ok(json) = serde_json::to_string(&event) {
        let _ = sqlx::query(
            "INSERT INTO audit_events (id, pool_id, timestamp, event_json) VALUES (?, ?, ?, ?)",
        )
        .bind(&event.id)
        .bind(&event.pool_id)
        .bind(event.timestamp.to_rfc3339())
        .bind(json)
        .execute(db)
        .await;
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/pools", post(create_pool))
        .route("/api/pools/:pool_id", get(get_pool))
        .route("/api/pools/:pool_id/pause", post(set_pool_pause))
        .route("/api/pools/:pool_id/invites", post(create_invite))
        .route("/api/join", post(submit_join))
        .route("/api/join/:request_id", get(get_join_status))
        .route("/api/workers/browser/register", post(register_browser_worker))
        .route("/api/pools/:pool_id/requests", get(list_join_requests))
        .route("/api/pools/:pool_id/requests/bulk-approve", post(bulk_approve_join))
        .route("/api/pools/:pool_id/requests/:request_id/approve", post(approve_join))
        .route("/api/pools/:pool_id/requests/:request_id/reject", post(reject_join))
        .route("/api/pools/:pool_id/nodes", get(list_nodes))
        .route("/api/pools/:pool_id/nodes/:node_id/revoke", post(revoke_node))
        .route("/api/pools/:pool_id/telemetry-summary", get(telemetry_summary))
        .route("/api/heartbeat", post(heartbeat))
        .route("/api/jobs", post(submit_job))
        .route("/api/pools/:pool_id/jobs", get(list_jobs))
        .route("/api/jobs/:job_id", get(get_job))
        .route("/api/jobs/:job_id/cancel", post(cancel_job))
        .route("/api/tasks/claim", post(claim_task))
        .route("/api/tasks/:task_id/heartbeat", post(task_heartbeat))
        .route("/api/tasks/:task_id/checkpoint", post(task_checkpoint))
        .route("/api/tasks/:task_id/complete", post(complete_task))
        .route("/api/tasks/:task_id/fail", post(fail_task))
        .route("/api/pools/:pool_id/model-recommendation", get(model_recommendation))
        .route("/api/pools/:pool_id/layer-plan", get(layer_plan))
        .route("/api/pools/:pool_id/audit", get(list_audit))
        .route("/api/pools/:pool_id/audit/export", get(export_audit))
        .route("/api/pools/:pool_id/stragglers", get(list_stragglers))
        .route("/api/pools/:pool_id/hedge-stragglers", post(hedge_stragglers))
        .route("/api/manifests", post(register_manifest))
        .route("/api/manifests/:root_blake3", get(get_manifest))
        .route("/api/pools/:pool_id/manifests", get(list_manifests))
        .route("/api/blobs/:hash", put(put_blob).get(get_blob))
        .route("/api/sccache/:key", put(put_sccache).get(get_sccache))
        .route("/api/vault/objects", post(register_vault_object))
        .route("/api/pools/:pool_id/vault/objects", get(list_vault_objects))
        .route("/api/cache/prefix", post(put_prefix_cache))
        .route("/api/cache/prefix/:hash", get(get_prefix_cache))
        .route("/api/training/rounds", post(create_training_round).get(list_training_rounds))
        .route("/api/training/rounds/:round_id", get(get_training_round))
        .route("/api/training/rounds/:round_id/pseudo-gradient", post(submit_pseudo_gradient))
        .route("/ws/relay", get(ws_relay))
        .route("/ws/events", get(ws_events))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

fn api_err(code: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<serde_json::Value>) {
    (code, Json(serde_json::json!({ "error": msg.into() })))
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let relay_count = state.relay_peers.read().await.len();
    let blob_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blobs")
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);
    Json(serde_json::json!({
        "status": "ok",
        "service": "mesh-coordinator",
        "coordinator_node_id": state.identity.node_id(),
        "relay_connected_peers": relay_count,
        "cached_blobs": blob_count,
        "time": Utc::now().to_rfc3339()
    }))
}

async fn create_pool(
    State(state): State<AppState>,
    Json(req): Json<CreatePoolRequest>,
) -> impl IntoResponse {
    let pool_id = uuid::Uuid::new_v4().to_string();
    let now = Utc::now();
    let res = sqlx::query(
        "INSERT INTO pools (pool_id, name, owner_node_id, created_at, lab_admin_paused) VALUES (?, ?, ?, ?, 0)",
    )
    .bind(&pool_id)
    .bind(&req.name)
    .bind(&req.owner_node_id)
    .bind(now.to_rfc3339())
    .execute(&state.db)
    .await;
    if let Err(e) = res {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    write_audit(&state.db, &pool_id, &req.owner_node_id, &req.owner_node_id, "pool.created", format!("Created pool '{}'", req.name), None, None).await;
    (StatusCode::CREATED, Json(PoolSummary { pool_id, name: req.name, owner_node_id: req.owner_node_id, created_at: now, lab_admin_paused: false })).into_response()
}

async fn get_pool(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let row = sqlx::query("SELECT pool_id, name, owner_node_id, created_at, lab_admin_paused FROM pools WHERE pool_id = ?")
        .bind(&pool_id)
        .fetch_optional(&state.db)
        .await;
    match row {
        Ok(Some(r)) => Json(PoolSummary {
            pool_id: r.get("pool_id"),
            name: r.get("name"),
            owner_node_id: r.get("owner_node_id"),
            created_at: r.get::<String, _>("created_at").parse().unwrap_or_else(|_| Utc::now()),
            lab_admin_paused: r.get::<i64, _>("lab_admin_paused") != 0,
        }).into_response(),
        Ok(None) => api_err(StatusCode::NOT_FOUND, "pool not found").into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn set_pool_pause(
    State(state): State<AppState>,
    Path(pool_id): Path<String>,
    Json(req): Json<PoolPauseRequest>,
) -> impl IntoResponse {
    let res = sqlx::query("UPDATE pools SET lab_admin_paused = ? WHERE pool_id = ?")
        .bind(if req.paused { 1 } else { 0 })
        .bind(&pool_id)
        .execute(&state.db)
        .await;
    match res {
        Ok(done) if done.rows_affected() > 0 => {
            write_audit(
                &state.db,
                &pool_id,
                &req.actor_node_id,
                &req.actor_node_id,
                if req.paused { "pool.global_pause" } else { "pool.global_resume" },
                if req.paused { "Lab Admin global kill switch engaged" } else { "Lab Admin resumed pool" },
                None,
                None,
            ).await;
            Json(serde_json::json!({ "pool_id": pool_id, "lab_admin_paused": req.paused })).into_response()
        }
        Ok(_) => api_err(StatusCode::NOT_FOUND, "pool not found").into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn create_invite(
    State(state): State<AppState>,
    Path(pool_id): Path<String>,
    Json(req): Json<CreateInviteRequest>,
) -> impl IntoResponse {
    let code = generate_invite_code();
    let default_role = req.default_role.unwrap_or(NodeRole::Friend);
    let expires_at = Utc::now() + chrono::Duration::minutes(req.ttl_minutes.unwrap_or(1440));
    let max_uses = req.max_uses.unwrap_or(200);
    let role_json = serde_json::to_string(&default_role).unwrap_or_else(|_| "\"friend\"".into());

    let res = sqlx::query(
        "INSERT INTO invites (code, pool_id, default_role, expires_at, max_uses, used_count) VALUES (?, ?, ?, ?, ?, 0)",
    )
    .bind(&code)
    .bind(&pool_id)
    .bind(role_json)
    .bind(expires_at.to_rfc3339())
    .bind(max_uses as i64)
    .execute(&state.db)
    .await;
    if let Err(e) = res {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    (StatusCode::CREATED, Json(PoolInvite { code, pool_id, default_role, expires_at, max_uses, used_count: 0 })).into_response()
}

/// Zero-install registration for phones, tablets, Chromebooks, and browser worker tabs.
async fn register_browser_worker(
    State(state): State<AppState>,
    Json(req): Json<BrowserWorkerRegisterRequest>,
) -> impl IntoResponse {
    let id = NodeIdentity::generate();
    let node_id = id.node_id();
    let now = Utc::now();
    let card = NodeCard {
        node_id: node_id.clone(),
        display_name: req.display_name,
        pool_id: req.pool_id.clone(),
        role: NodeRole::Contributor,
        device_kind: req.device_kind,
        zone_id: req.zone_id,
        status: NodeStatus::Online,
        last_seen: now,
        caps: HardwareCaps {
            cpu_cores: req.cpu_cores.max(1),
            arch: "wasm32/browser".to_string(),
            os: "browser".to_string(),
            ram_total_mb: req.ram_mb.max(1024),
            ram_free_mb: req.ram_mb.max(512) / 2,
            ssd_quota_mb: 256,
            gpu_vendor: if req.has_webgpu { "WebGPU" } else { "CPU" }.to_string(),
            gpu_name: if req.has_webgpu { "WebGPU Adapter" } else { "Browser CPU" }.to_string(),
            vram_free_mb: if req.has_webgpu { 1024 } else { 0 },
            backend: if req.has_webgpu { GpuBackend::Vulkan } else { GpuBackend::Cpu },
            encoders: vec![],
            runners: vec![RunnerKind::Wasm],
            ram_bandwidth_gbps: 24.0,
        },
        guardrails: Guardrails {
            ac_only: false,
            min_battery_pct: 25,
            idle_only: false,
            idle_threshold_secs: 0,
            max_cpu_pct: 60,
            max_gpu_pct: 60,
            max_temp_c: 80,
            max_upload_mbps: 10,
            schedule_window: None,
            allow_docker: false,
            snoozed: !req.on_ac_power && req.battery_pct < 25,
        },
        net: NetMetrics { relay_only: true, ..Default::default() },
        endpoint: None,
    };
    let role_json = serde_json::to_string(&card.role).unwrap();
    let status_json = serde_json::to_string(&card.status).unwrap();
    let card_json = serde_json::to_string(&card).unwrap();
    let _ = sqlx::query(
        "INSERT OR REPLACE INTO nodes (pool_id, node_id, role, status, zone_id, last_seen, node_card_json) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&card.pool_id)
    .bind(&card.node_id)
    .bind(&role_json)
    .bind(&status_json)
    .bind(&card.zone_id)
    .bind(now.to_rfc3339())
    .bind(&card_json)
    .execute(&state.db)
    .await;

    write_audit(&state.db, &card.pool_id, &node_id, &node_id, "worker.browser_joined", format!("Zero-install {:?} worker '{}' joined zone '{}'", card.device_kind, card.display_name, card.zone_id), None, None).await;
    (StatusCode::CREATED, Json(card)).into_response()
}

async fn submit_join(
    State(state): State<AppState>,
    Json(req): Json<JoinRequestPayload>,
) -> impl IntoResponse {
    let row = sqlx::query("SELECT pool_id, default_role, expires_at, max_uses, used_count FROM invites WHERE code = ?")
        .bind(&req.invite_code)
        .fetch_optional(&state.db)
        .await;
    let Ok(Some(inv)) = row else {
        return api_err(StatusCode::NOT_FOUND, "invalid invite code").into_response();
    };
    let expires_at: chrono::DateTime<Utc> = inv.get::<String, _>("expires_at").parse().unwrap_or_else(|_| Utc::now());
    let used: i64 = inv.get("used_count");
    let max_uses: i64 = inv.get("max_uses");
    if Utc::now() > expires_at || used >= max_uses {
        return api_err(StatusCode::GONE, "invite expired or exhausted").into_response();
    }
    let pool_id: String = inv.get("pool_id");
    let request_id = uuid::Uuid::new_v4().to_string();
    let now = Utc::now();
    let mut card = req.node_card;
    card.pool_id = pool_id.clone();
    card.status = NodeStatus::Pending;
    card.last_seen = now;
    let card_json = serde_json::to_string(&card).unwrap();

    let _ = sqlx::query("UPDATE invites SET used_count = used_count + 1 WHERE code = ?")
        .bind(&req.invite_code)
        .execute(&state.db)
        .await;
    let res = sqlx::query(
        "INSERT INTO join_requests (request_id, pool_id, invite_code, node_id, display_name, zone_id, requested_at, status, node_card_json) VALUES (?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
    )
    .bind(&request_id)
    .bind(&pool_id)
    .bind(&req.invite_code)
    .bind(&card.node_id)
    .bind(&card.display_name)
    .bind(&card.zone_id)
    .bind(now.to_rfc3339())
    .bind(&card_json)
    .execute(&state.db)
    .await;
    if let Err(e) = res {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    write_audit(&state.db, &pool_id, &card.node_id, &card.node_id, "join.requested", format!("Node '{}' requested to join zone '{}'", card.display_name, card.zone_id), None, None).await;
    (StatusCode::CREATED, Json(JoinRequestRecord { request_id, pool_id, invite_code: req.invite_code, node_id: card.node_id.clone(), display_name: card.display_name.clone(), zone_id: card.zone_id.clone(), requested_at: now, status: "pending".to_string(), assigned_role: None, node_card: card })).into_response()
}

async fn list_join_requests(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let rows = sqlx::query("SELECT request_id, pool_id, invite_code, node_id, display_name, zone_id, requested_at, status, assigned_role, node_card_json FROM join_requests WHERE pool_id = ? ORDER BY requested_at DESC")
        .bind(&pool_id)
        .fetch_all(&state.db)
        .await;
    let Ok(rows) = rows else {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, "db error").into_response();
    };
    let out: Vec<JoinRequestRecord> = rows
        .into_iter()
        .filter_map(|r| {
            let card: NodeCard = serde_json::from_str(&r.get::<String, _>("node_card_json")).ok()?;
            let role_s: Option<String> = r.get("assigned_role");
            let assigned_role = role_s.and_then(|s| serde_json::from_str(&s).ok());
            Some(JoinRequestRecord {
                request_id: r.get("request_id"),
                pool_id: r.get("pool_id"),
                invite_code: r.get("invite_code"),
                node_id: r.get("node_id"),
                display_name: r.get("display_name"),
                zone_id: r.get("zone_id"),
                requested_at: r.get::<String, _>("requested_at").parse().unwrap_or_else(|_| Utc::now()),
                status: r.get("status"),
                assigned_role,
                node_card: card,
            })
        })
        .collect();
    Json(out).into_response()
}

async fn approve_single_join(db: &SqlitePool, pool_id: &str, request_id: &str, role: NodeRole, approver: &str) -> Option<NodeCard> {
    let r = sqlx::query("SELECT node_card_json FROM join_requests WHERE pool_id = ? AND request_id = ?")
        .bind(pool_id)
        .bind(request_id)
        .fetch_optional(db)
        .await
        .ok()??;
    let mut card: NodeCard = serde_json::from_str(&r.get::<String, _>("node_card_json")).ok()?;
    card.role = role;
    card.status = NodeStatus::Online;
    card.last_seen = Utc::now();
    let role_json = serde_json::to_string(&role).unwrap();
    let status_json = serde_json::to_string(&card.status).unwrap();
    let card_json = serde_json::to_string(&card).unwrap();
    let _ = sqlx::query("UPDATE join_requests SET status = 'approved', assigned_role = ?, node_card_json = ? WHERE request_id = ?")
        .bind(&role_json)
        .bind(&card_json)
        .bind(request_id)
        .execute(db)
        .await;
    let _ = sqlx::query("INSERT OR REPLACE INTO nodes (pool_id, node_id, role, status, zone_id, last_seen, node_card_json) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(pool_id)
        .bind(&card.node_id)
        .bind(&role_json)
        .bind(&status_json)
        .bind(&card.zone_id)
        .bind(card.last_seen.to_rfc3339())
        .bind(&card_json)
        .execute(db)
        .await;
    write_audit(db, pool_id, &card.node_id, approver, "join.approved", format!("Approved node '{}' as {:?}", card.display_name, role), None, None).await;
    Some(card)
}

async fn approve_join(
    State(state): State<AppState>,
    Path((pool_id, request_id)): Path<(String, String)>,
    Json(req): Json<ApproveJoinRequest>,
) -> impl IntoResponse {
    match approve_single_join(&state.db, &pool_id, &request_id, req.role, &req.approver_node_id).await {
        Some(card) => Json(card).into_response(),
        None => api_err(StatusCode::NOT_FOUND, "join request not found").into_response(),
    }
}

async fn bulk_approve_join(
    State(state): State<AppState>,
    Path(pool_id): Path<String>,
    Json(req): Json<BulkApproveRequest>,
) -> impl IntoResponse {
    let ids: Vec<String> = if req.request_ids.is_empty() {
        sqlx::query("SELECT request_id FROM join_requests WHERE pool_id = ? AND status = 'pending'")
            .bind(&pool_id)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.get("request_id"))
            .collect()
    } else {
        req.request_ids
    };
    let mut approved = Vec::new();
    for id in ids {
        if let Some(card) = approve_single_join(&state.db, &pool_id, &id, req.role, &req.approver_node_id).await {
            approved.push(card.node_id);
        }
    }
    Json(serde_json::json!({ "approved_count": approved.len(), "node_ids": approved })).into_response()
}

async fn get_join_status(State(state): State<AppState>, Path(request_id): Path<String>) -> impl IntoResponse {
    let row = sqlx::query("SELECT request_id, pool_id, invite_code, node_id, display_name, zone_id, requested_at, status, assigned_role, node_card_json FROM join_requests WHERE request_id = ?")
        .bind(&request_id)
        .fetch_optional(&state.db)
        .await;
    match row {
        Ok(Some(r)) => {
            let Ok(card) = serde_json::from_str::<NodeCard>(&r.get::<String, _>("node_card_json")) else {
                return api_err(StatusCode::INTERNAL_SERVER_ERROR, "corrupt join record").into_response();
            };
            let role_s: Option<String> = r.get("assigned_role");
            let assigned_role = role_s.and_then(|s| serde_json::from_str(&s).ok());
            Json(JoinRequestRecord {
                request_id: r.get("request_id"),
                pool_id: r.get("pool_id"),
                invite_code: r.get("invite_code"),
                node_id: r.get("node_id"),
                display_name: r.get("display_name"),
                zone_id: r.get("zone_id"),
                requested_at: r.get::<String, _>("requested_at").parse().unwrap_or_else(|_| Utc::now()),
                status: r.get("status"),
                assigned_role,
                node_card: card,
            }).into_response()
        }
        Ok(None) => api_err(StatusCode::NOT_FOUND, "join request not found").into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn reject_join(State(state): State<AppState>, Path((pool_id, request_id)): Path<(String, String)>) -> impl IntoResponse {
    let _ = sqlx::query("UPDATE join_requests SET status = 'rejected' WHERE pool_id = ? AND request_id = ?")
        .bind(&pool_id)
        .bind(&request_id)
        .execute(&state.db)
        .await;
    write_audit(&state.db, &pool_id, &request_id, "owner", "join.rejected", format!("Owner rejected join request {request_id}"), None, None).await;
    Json(serde_json::json!({ "request_id": request_id, "status": "rejected" })).into_response()
}

pub async fn fetch_pool_nodes(db: &SqlitePool, pool_id: &str, stale_secs: i64) -> Vec<NodeCard> {
    let rows = sqlx::query("SELECT node_card_json, status, last_seen FROM nodes WHERE pool_id = ?")
        .bind(pool_id)
        .fetch_all(db)
        .await
        .unwrap_or_default();
    let now = Utc::now();
    rows.into_iter()
        .filter_map(|r| {
            let mut card: NodeCard = serde_json::from_str(&r.get::<String, _>("node_card_json")).ok()?;
            if let Ok(st) = serde_json::from_str::<NodeStatus>(&r.get::<String, _>("status")) {
                card.status = st;
            }
            if let Ok(ls) = r.get::<String, _>("last_seen").parse::<chrono::DateTime<Utc>>() {
                card.last_seen = ls;
                if matches!(card.status, NodeStatus::Online | NodeStatus::Busy) && (now - ls).num_seconds() > stale_secs {
                    card.status = NodeStatus::Offline;
                }
            }
            Some(card)
        })
        .collect()
}

async fn list_nodes(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    Json(fetch_pool_nodes(&state.db, &pool_id, state.node_stale_secs).await).into_response()
}

async fn telemetry_summary(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let nodes = fetch_pool_nodes(&state.db, &pool_id, state.node_stale_secs).await;
    let mut by_device_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_tier: BTreeMap<String, usize> = BTreeMap::new();
    let mut online_nodes = 0usize;
    let mut estimated_active_watts = 0.0f32;
    for n in &nodes {
        let dk = serde_json::to_string(&n.device_kind).unwrap_or_default().trim_matches('"').to_string();
        *by_device_kind.entry(dk).or_insert(0) += 1;
        *by_tier.entry(n.tier().label().to_string()).or_insert(0) += 1;
        if matches!(n.status, NodeStatus::Online | NodeStatus::Busy) && !n.guardrails.snoozed {
            online_nodes += 1;
            estimated_active_watts += n.device_kind.estimated_active_watts(n.tier());
        }
    }
    let campus_ingress_saved_pct = if online_nodes > 1 {
        ((1.0 - 1.0 / online_nodes as f32) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    let done: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE pool_id = ? AND status = 'done'").bind(&pool_id).fetch_one(&state.db).await.unwrap_or(0);
    let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE pool_id = ? AND status = 'queued'").bind(&pool_id).fetch_one(&state.db).await.unwrap_or(0);
    let running: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE pool_id = ? AND status IN ('leased','running')").bind(&pool_id).fetch_one(&state.db).await.unwrap_or(0);

    Json(TelemetrySummary {
        pool_id,
        total_nodes: nodes.len(),
        online_nodes,
        by_device_kind,
        by_tier,
        estimated_active_watts: (estimated_active_watts * 10.0).round() / 10.0,
        estimated_10h_kwh: (estimated_active_watts * 10.0 / 1000.0 * 100.0).round() / 100.0,
        campus_ingress_saved_pct,
        tasks_done: done as usize,
        tasks_queued: queued as usize,
        tasks_running: running as usize,
    }).into_response()
}

async fn revoke_node(State(state): State<AppState>, Path((pool_id, node_id)): Path<(String, String)>) -> impl IntoResponse {
    let status_json = serde_json::to_string(&NodeStatus::Revoked).unwrap();
    let _ = sqlx::query("UPDATE nodes SET status = ? WHERE pool_id = ? AND node_id = ?")
        .bind(&status_json)
        .bind(&pool_id)
        .bind(&node_id)
        .execute(&state.db)
        .await;
    state.relay_peers.write().await.remove(&(pool_id.clone(), node_id.clone()));
    write_audit(&state.db, &pool_id, &node_id, "owner", "node.revoked", "Node membership revoked; relay session dropped", None, None).await;
    Json(serde_json::json!({ "node_id": node_id, "status": "revoked" })).into_response()
}

async fn heartbeat(State(state): State<AppState>, Json(req): Json<HeartbeatRequest>) -> impl IntoResponse {
    let mut card = req.node_card;
    let existing = sqlx::query("SELECT status, role FROM nodes WHERE pool_id = ? AND node_id = ?")
        .bind(&card.pool_id)
        .bind(&card.node_id)
        .fetch_optional(&state.db)
        .await;
    if let Ok(Some(r)) = existing {
        let cur_status: NodeStatus = serde_json::from_str(&r.get::<String, _>("status")).unwrap_or(NodeStatus::Online);
        if cur_status == NodeStatus::Revoked {
            return api_err(StatusCode::FORBIDDEN, "node has been revoked").into_response();
        }
        if let Ok(role) = serde_json::from_str::<NodeRole>(&r.get::<String, _>("role")) {
            card.role = role;
        }
    }
    card.last_seen = Utc::now();
    if card.guardrails.snoozed {
        card.status = NodeStatus::Snoozed;
    }
    let role_json = serde_json::to_string(&card.role).unwrap();
    let status_json = serde_json::to_string(&card.status).unwrap();
    let card_json = serde_json::to_string(&card).unwrap();
    let _ = sqlx::query(
        "INSERT OR REPLACE INTO nodes (pool_id, node_id, role, status, zone_id, last_seen, node_card_json) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&card.pool_id)
    .bind(&card.node_id)
    .bind(&role_json)
    .bind(&status_json)
    .bind(&card.zone_id)
    .bind(card.last_seen.to_rfc3339())
    .bind(&card_json)
    .execute(&state.db)
    .await;

    let paused = sqlx::query("SELECT lab_admin_paused FROM pools WHERE pool_id = ?")
        .bind(&card.pool_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .map(|r| r.get::<i64, _>("lab_admin_paused") != 0)
        .unwrap_or(false);
    Json(HeartbeatResponse { accepted: true, pool_paused: paused, server_time: Utc::now() }).into_response()
}

async fn submit_job(State(state): State<AppState>, Json(req): Json<SubmitJobRequest>) -> impl IntoResponse {
    let job_id = uuid::Uuid::new_v4().to_string();
    let now = Utc::now();
    let job = JobSpec {
        job_id: job_id.clone(),
        title: req.title,
        owner_id: req.owner_id,
        pool_id: req.pool_id,
        runner: req.runner,
        model_id: req.model_id,
        input_hashes: req.input_hashes,
        params: req.params,
        requirements: req.requirements,
        priority: req.priority,
        split_policy: req.split_policy,
        created_at: now,
    };
    let tasks = split_job_into_tasks(&job);
    let _ = sqlx::query("INSERT INTO jobs (job_id, pool_id, owner_id, title, runner, status, created_at, job_spec_json) VALUES (?, ?, ?, ?, ?, 'queued', ?, ?)")
        .bind(&job.job_id)
        .bind(&job.pool_id)
        .bind(&job.owner_id)
        .bind(&job.title)
        .bind(job.runner.as_str())
        .bind(now.to_rfc3339())
        .bind(serde_json::to_string(&job).unwrap())
        .execute(&state.db)
        .await;
    for t in &tasks {
        let _ = sqlx::query("INSERT INTO tasks (task_id, job_id, pool_id, node_id, runner, status, attempt, max_attempts, lease_expires_at, task_json) VALUES (?, ?, ?, NULL, ?, 'queued', 0, ?, NULL, ?)")
            .bind(&t.task_id)
            .bind(&t.job_id)
            .bind(&t.pool_id)
            .bind(t.runner.as_str())
            .bind(t.max_attempts as i64)
            .bind(serde_json::to_string(t).unwrap())
            .execute(&state.db)
            .await;
    }
    write_audit(&state.db, &job.pool_id, &job.owner_id, &job.owner_id, "job.submitted", format!("Submitted '{}' ({}) split into {} task(s)", job.title, job.runner.as_str(), tasks.len()), Some(job.job_id.clone()), None).await;
    (StatusCode::CREATED, Json(JobStatusResponse { queued_count: tasks.len(), job, tasks, done_count: 0, running_count: 0, failed_count: 0, status: "queued".to_string() })).into_response()
}

pub async fn build_job_status(db: &SqlitePool, job_id: &str) -> Option<JobStatusResponse> {
    let jrow = sqlx::query("SELECT job_spec_json FROM jobs WHERE job_id = ?").bind(job_id).fetch_optional(db).await.ok()??;
    let job: JobSpec = serde_json::from_str(&jrow.get::<String, _>("job_spec_json")).ok()?;
    let trows = sqlx::query("SELECT task_json FROM tasks WHERE job_id = ?").bind(job_id).fetch_all(db).await.unwrap_or_default();
    let tasks: Vec<TaskLease> = trows.into_iter().filter_map(|r| serde_json::from_str(&r.get::<String, _>("task_json")).ok()).collect();
    let done_count = tasks.iter().filter(|t| t.status == TaskStatus::Done).count();
    let running_count = tasks.iter().filter(|t| matches!(t.status, TaskStatus::Leased | TaskStatus::Running)).count();
    let queued_count = tasks.iter().filter(|t| t.status == TaskStatus::Queued).count();
    let failed_count = tasks.iter().filter(|t| t.status == TaskStatus::Failed).count();
    let cancelled_count = tasks.iter().filter(|t| t.status == TaskStatus::Cancelled).count();
    let status = if !tasks.is_empty() && done_count == tasks.len() { "done" } else if cancelled_count > 0 && queued_count == 0 && running_count == 0 { "cancelled" } else if failed_count > 0 && queued_count == 0 && running_count == 0 { "failed" } else if running_count > 0 { "running" } else { "queued" }.to_string();
    Some(JobStatusResponse { job, tasks, done_count, running_count, queued_count, failed_count, status })
}

async fn get_job(State(state): State<AppState>, Path(job_id): Path<String>) -> impl IntoResponse {
    match build_job_status(&state.db, &job_id).await {
        Some(s) => Json(s).into_response(),
        None => api_err(StatusCode::NOT_FOUND, "job not found").into_response(),
    }
}

async fn list_jobs(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let rows = sqlx::query("SELECT job_id FROM jobs WHERE pool_id = ? ORDER BY created_at DESC LIMIT 50").bind(&pool_id).fetch_all(&state.db).await.unwrap_or_default();
    let mut out = Vec::new();
    for r in rows {
        if let Some(s) = build_job_status(&state.db, &r.get::<String, _>("job_id")).await {
            out.push(s);
        }
    }
    Json(out).into_response()
}

async fn cancel_job(State(state): State<AppState>, Path(job_id): Path<String>) -> impl IntoResponse {
    let rows = sqlx::query("SELECT task_id, task_json FROM tasks WHERE job_id = ?").bind(&job_id).fetch_all(&state.db).await.unwrap_or_default();
    for r in rows {
        if let Ok(mut t) = serde_json::from_str::<TaskLease>(&r.get::<String, _>("task_json")) {
            if !matches!(t.status, TaskStatus::Done | TaskStatus::Failed) {
                t.status = TaskStatus::Cancelled;
                let _ = sqlx::query("UPDATE tasks SET status = 'cancelled', task_json = ? WHERE task_id = ?").bind(serde_json::to_string(&t).unwrap()).bind(&t.task_id).execute(&state.db).await;
            }
        }
    }
    Json(serde_json::json!({ "job_id": job_id, "status": "cancelled" })).into_response()
}

async fn claim_task(State(state): State<AppState>, Json(req): Json<ClaimTaskRequest>) -> impl IntoResponse {
    let paused = sqlx::query("SELECT lab_admin_paused FROM pools WHERE pool_id = ?").bind(&req.pool_id).fetch_optional(&state.db).await.ok().flatten().map(|r| r.get::<i64, _>("lab_admin_paused") != 0).unwrap_or(false);
    if paused {
        return Json(ClaimTaskResponse { task: None }).into_response();
    }
    let node_row = sqlx::query("SELECT status FROM nodes WHERE pool_id = ? AND node_id = ?").bind(&req.pool_id).bind(&req.node_id).fetch_optional(&state.db).await.ok().flatten();
    if let Some(r) = node_row {
        if let Ok(NodeStatus::Revoked) = serde_json::from_str(&r.get::<String, _>("status")) {
            return api_err(StatusCode::FORBIDDEN, "node is revoked").into_response();
        }
    }
    // Prefer tasks NOT just paused by this node so another healthy helper takes over immediately.
    let rows = sqlx::query("SELECT task_id, task_json FROM tasks WHERE pool_id = ? AND status = 'queued' LIMIT 16")
        .bind(&req.pool_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    if rows.is_empty() {
        return Json(ClaimTaskResponse { task: None }).into_response();
    }
    let mut chosen: Option<(String, TaskLease)> = None;
    for r in rows {
        let tid: String = r.get("task_id");
        let Ok(t) = serde_json::from_str::<TaskLease>(&r.get::<String, _>("task_json")) else { continue; };
        let avoided = t.last_paused_node_id.as_deref() == Some(req.node_id.as_str());
        if !avoided {
            chosen = Some((tid, t));
            break;
        }
        if chosen.is_none() {
            chosen = Some((tid, t));
        }
    }
    let Some((task_id, mut task)) = chosen else {
        return Json(ClaimTaskResponse { task: None }).into_response();
    };
    let expires_at = Utc::now() + chrono::Duration::seconds(state.lease_ttl_secs);
    let token = SignedCapabilityToken::issue(&state.identity, task.task_id.clone(), task.job_id.clone(), task.pool_id.clone(), req.node_id.clone(), task.runner, state.lease_ttl_secs, 80, 8192, state.lease_ttl_secs.max(60) as u64).ok().and_then(|t| t.encode().ok());
    task.node_id = Some(req.node_id.clone());
    task.status = TaskStatus::Leased;
    task.attempt += 1;
    task.lease_expires_at = Some(expires_at);
    task.capability_token = token;
    let updated = sqlx::query("UPDATE tasks SET node_id = ?, status = 'leased', attempt = ?, lease_expires_at = ?, task_json = ? WHERE task_id = ? AND status = 'queued'")
        .bind(&req.node_id)
        .bind(task.attempt as i64)
        .bind(expires_at.to_rfc3339())
        .bind(serde_json::to_string(&task).unwrap())
        .bind(&task_id)
        .execute(&state.db)
        .await;
    match updated {
        Ok(res) if res.rows_affected() == 1 => {
            write_audit(&state.db, &task.pool_id, &req.node_id, &req.node_id, "task.leased", format!("Leased {} task (attempt {})", task.runner.as_str(), task.attempt), Some(task.job_id.clone()), Some(task.task_id.clone())).await;
            Json(ClaimTaskResponse { task: Some(task) }).into_response()
        }
        _ => Json(ClaimTaskResponse { task: None }).into_response(),
    }
}

async fn task_heartbeat(State(state): State<AppState>, Path(task_id): Path<String>, Json(req): Json<TaskHeartbeatRequest>) -> impl IntoResponse {
    let Ok(Some(r)) = sqlx::query("SELECT task_json FROM tasks WHERE task_id = ?").bind(&task_id).fetch_optional(&state.db).await else {
        return api_err(StatusCode::NOT_FOUND, "task not found").into_response();
    };
    let mut task: TaskLease = serde_json::from_str(&r.get::<String, _>("task_json")).unwrap();
    if task.node_id.as_deref() != Some(req.node_id.as_str()) {
        return api_err(StatusCode::FORBIDDEN, "task leased to another node").into_response();
    }
    let ext = req.extend_secs.unwrap_or(state.lease_ttl_secs).clamp(5, 300);
    let expires_at = Utc::now() + chrono::Duration::seconds(ext);
    task.status = TaskStatus::Running;
    task.lease_expires_at = Some(expires_at);
    let _ = sqlx::query("UPDATE tasks SET status = 'running', lease_expires_at = ?, task_json = ? WHERE task_id = ?")
        .bind(expires_at.to_rfc3339())
        .bind(serde_json::to_string(&task).unwrap())
        .bind(&task_id)
        .execute(&state.db)
        .await;
    Json(serde_json::json!({ "task_id": task_id, "lease_expires_at": expires_at })).into_response()
}

async fn task_checkpoint(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    Json(req): Json<mesh_core::TaskCheckpointRequest>,
) -> impl IntoResponse {
    let Ok(Some(r)) = sqlx::query("SELECT task_json FROM tasks WHERE task_id = ?").bind(&task_id).fetch_optional(&state.db).await else {
        return api_err(StatusCode::NOT_FOUND, "task not found").into_response();
    };
    let mut task: TaskLease = serde_json::from_str(&r.get::<String, _>("task_json")).unwrap();
    if task.node_id.as_deref() != Some(req.node_id.as_str()) {
        return api_err(StatusCode::FORBIDDEN, "task leased to another node").into_response();
    }
    task.checkpoint = Some(req.checkpoint.clone());
    let _ = sqlx::query("UPDATE tasks SET task_json = ? WHERE task_id = ?")
        .bind(serde_json::to_string(&task).unwrap())
        .bind(&task_id)
        .execute(&state.db)
        .await;
    let _ = state.event_bus.send((
        task.pool_id.clone(),
        serde_json::json!({ "event": "task.checkpoint", "task_id": task_id, "node_id": req.node_id }).to_string(),
    ));
    Json(serde_json::json!({ "task_id": task_id, "checkpoint": task.checkpoint })).into_response()
}

async fn complete_task(State(state): State<AppState>, Path(task_id): Path<String>, Json(req): Json<CompleteTaskRequest>) -> impl IntoResponse {
    let Ok(Some(r)) = sqlx::query("SELECT task_json FROM tasks WHERE task_id = ?").bind(&task_id).fetch_optional(&state.db).await else {
        return api_err(StatusCode::NOT_FOUND, "task not found").into_response();
    };
    let mut task: TaskLease = serde_json::from_str(&r.get::<String, _>("task_json")).unwrap();
    task.status = TaskStatus::Done;
    task.node_id = Some(req.node_id.clone());
    task.output_hashes = req.output_hashes;
    task.metrics = req.metrics;
    task.lease_expires_at = None;
    let _ = sqlx::query("UPDATE tasks SET status = 'done', lease_expires_at = NULL, task_json = ? WHERE task_id = ?")
        .bind(serde_json::to_string(&task).unwrap())
        .bind(&task_id)
        .execute(&state.db)
        .await;
    write_audit(&state.db, &task.pool_id, &req.node_id, &req.node_id, "task.done", format!("Completed in {} ms", task.metrics.duration_ms), Some(task.job_id.clone()), Some(task.task_id.clone())).await;
    Json(task).into_response()
}

async fn fail_task(State(state): State<AppState>, Path(task_id): Path<String>, Json(req): Json<FailTaskRequest>) -> impl IntoResponse {
    let Ok(Some(r)) = sqlx::query("SELECT task_json FROM tasks WHERE task_id = ?").bind(&task_id).fetch_optional(&state.db).await else {
        return api_err(StatusCode::NOT_FOUND, "task not found").into_response();
    };
    let mut task: TaskLease = serde_json::from_str(&r.get::<String, _>("task_json")).unwrap();
    task.last_error = Some(req.error.clone());
    task.lease_expires_at = None;
    if req.paused_by_guardrail {
        // Dynamic pause (battery low, AC unplugged, thermal cap, user pause/reject):
        // roll back the attempt counter so transient device state NEVER kills a job!
        task.attempt = task.attempt.saturating_sub(1);
        task.last_paused_node_id = Some(req.node_id.clone());
        task.status = TaskStatus::Queued;
        task.node_id = None;
    } else if req.retryable && task.attempt < task.max_attempts {
        task.status = TaskStatus::Queued;
        task.node_id = None;
    } else {
        task.status = TaskStatus::Failed;
    }
    let st_str = if task.status == TaskStatus::Queued { "queued" } else { "failed" };
    let _ = sqlx::query("UPDATE tasks SET status = ?, node_id = ?, attempt = ?, lease_expires_at = NULL, task_json = ? WHERE task_id = ?")
        .bind(st_str)
        .bind(&task.node_id)
        .bind(task.attempt as i64)
        .bind(serde_json::to_string(&task).unwrap())
        .bind(&task_id)
        .execute(&state.db)
        .await;
    let action = if req.paused_by_guardrail { "task.paused_dynamic" } else { "task.failed" };
    write_audit(&state.db, &task.pool_id, &req.node_id, &req.node_id, action, format!("{} (requeued={})", req.error, task.status == TaskStatus::Queued), Some(task.job_id.clone()), Some(task.task_id.clone())).await;
    Json(task).into_response()
}

pub async fn reap_expired_leases(db: &SqlitePool) -> usize {
    let now = Utc::now().to_rfc3339();
    let rows = sqlx::query("SELECT task_id, task_json FROM tasks WHERE status IN ('leased', 'running') AND lease_expires_at IS NOT NULL AND lease_expires_at <= ?")
        .bind(&now)
        .fetch_all(db)
        .await
        .unwrap_or_default();
    let mut requeued = 0usize;
    for r in rows {
        let Ok(mut task) = serde_json::from_str::<TaskLease>(&r.get::<String, _>("task_json")) else { continue; };
        let prev_node = task.node_id.clone().unwrap_or_else(|| "unknown".into());
        task.lease_expires_at = None;
        task.node_id = None;
        if task.attempt < task.max_attempts {
            task.status = TaskStatus::Queued;
            task.last_error = Some("lease expired (node offline/lid closed); re-dispatched".to_string());
            let _ = sqlx::query("UPDATE tasks SET status = 'queued', node_id = NULL, lease_expires_at = NULL, task_json = ? WHERE task_id = ?")
                .bind(serde_json::to_string(&task).unwrap())
                .bind(&task.task_id)
                .execute(db)
                .await;
            write_audit(db, &task.pool_id, &prev_node, "coordinator", "task.lease_expired", "Lease expired; automatically requeued for another node", Some(task.job_id.clone()), Some(task.task_id.clone())).await;
            requeued += 1;
        } else {
            task.status = TaskStatus::Failed;
            let _ = sqlx::query("UPDATE tasks SET status = 'failed', lease_expires_at = NULL, task_json = ? WHERE task_id = ?")
                .bind(serde_json::to_string(&task).unwrap())
                .bind(&task.task_id)
                .execute(db)
                .await;
        }
    }
    requeued
}

async fn model_recommendation(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    Json(recommend_frontier_model(&fetch_pool_nodes(&state.db, &pool_id, state.node_stale_secs).await)).into_response()
}

#[derive(Deserialize)]
struct LayerPlanQuery { total_layers: Option<u32>, required_memory_mb: Option<u64> }

async fn layer_plan(State(state): State<AppState>, Path(pool_id): Path<String>, Query(q): Query<LayerPlanQuery>) -> impl IntoResponse {
    let nodes = fetch_pool_nodes(&state.db, &pool_id, state.node_stale_secs).await;
    let rec = recommend_frontier_model(&nodes);
    let required = q.required_memory_mb.unwrap_or(rec.recommended.min_memory_gb * 1024);
    let plan = plan_llm_layers(&nodes, q.total_layers.unwrap_or(40), required);
    Json(serde_json::json!({ "recommendation": rec, "layer_plan": plan })).into_response()
}

async fn fetch_audit(db: &SqlitePool, pool_id: &str) -> Vec<AuditEvent> {
    sqlx::query("SELECT event_json FROM audit_events WHERE pool_id = ? ORDER BY timestamp DESC LIMIT 500")
        .bind(pool_id)
        .fetch_all(db)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| serde_json::from_str(&r.get::<String, _>("event_json")).ok())
        .collect()
}

async fn list_audit(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    Json(fetch_audit(&state.db, &pool_id).await).into_response()
}

#[derive(Deserialize)]
struct ExportQuery { format: Option<String> }

async fn export_audit(State(state): State<AppState>, Path(pool_id): Path<String>, Query(q): Query<ExportQuery>) -> impl IntoResponse {
    let events = fetch_audit(&state.db, &pool_id).await;
    if q.format.as_deref() == Some("csv") {
        let mut csv = String::from("timestamp,action,node_id,actor_id,job_id,task_id,detail\n");
        for e in events {
            let safe_detail = e.detail.replace('"', "\"\"");
            csv.push_str(&format!("{},{},{},{},{},{},\"{}\"\n", e.timestamp.to_rfc3339(), e.action, e.node_id, e.actor_id, e.job_id.unwrap_or_default(), e.task_id.unwrap_or_default(), safe_detail));
        }
        ([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], csv).into_response()
    } else {
        Json(events).into_response()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RegisterManifestPayload {
    pub pool_id: String,
    pub manifest: mesh_core::BlobManifest,
}

async fn register_manifest(State(state): State<AppState>, Json(req): Json<RegisterManifestPayload>) -> impl IntoResponse {
    let json = serde_json::to_string(&req.manifest).unwrap();
    let _ = sqlx::query("INSERT OR REPLACE INTO blob_manifests (root_blake3, pool_id, manifest_json) VALUES (?, ?, ?)")
        .bind(&req.manifest.root_blake3)
        .bind(&req.pool_id)
        .bind(&json)
        .execute(&state.db)
        .await;
    (StatusCode::CREATED, Json(req.manifest)).into_response()
}

async fn get_manifest(State(state): State<AppState>, Path(root_blake3): Path<String>) -> impl IntoResponse {
    match sqlx::query("SELECT manifest_json FROM blob_manifests WHERE root_blake3 = ?")
        .bind(&root_blake3)
        .fetch_optional(&state.db)
        .await
    {
        Ok(Some(r)) => match serde_json::from_str::<mesh_core::BlobManifest>(&r.get::<String, _>("manifest_json")) {
            Ok(m) => Json(m).into_response(),
            Err(_) => api_err(StatusCode::INTERNAL_SERVER_ERROR, "corrupt manifest").into_response(),
        },
        _ => api_err(StatusCode::NOT_FOUND, "manifest not found").into_response(),
    }
}

async fn list_manifests(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let out: Vec<mesh_core::BlobManifest> = sqlx::query("SELECT manifest_json FROM blob_manifests WHERE pool_id = ?")
        .bind(&pool_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| serde_json::from_str(&r.get::<String, _>("manifest_json")).ok())
        .collect();
    Json(out).into_response()
}

async fn compute_stragglers(db: &SqlitePool, pool_id: &str) -> (u64, Vec<TaskLease>) {
    let done_rows = sqlx::query("SELECT task_json FROM tasks WHERE pool_id = ? AND status = 'done'")
        .bind(pool_id)
        .fetch_all(db)
        .await
        .unwrap_or_default();
    let mut durations: Vec<u64> = done_rows
        .into_iter()
        .filter_map(|r| serde_json::from_str::<TaskLease>(&r.get::<String, _>("task_json")).ok())
        .map(|t| t.metrics.duration_ms)
        .filter(|&d| d > 0)
        .collect();
    if durations.is_empty() {
        return (0, Vec::new());
    }
    durations.sort_unstable();
    let median_ms = durations[durations.len() / 2];

    let active_rows = sqlx::query("SELECT task_json FROM tasks WHERE pool_id = ? AND status IN ('leased', 'running')")
        .bind(pool_id)
        .fetch_all(db)
        .await
        .unwrap_or_default();
    let now = Utc::now();
    let mut stragglers = Vec::new();
    for r in active_rows {
        if let Ok(t) = serde_json::from_str::<TaskLease>(&r.get::<String, _>("task_json")) {
            let elapsed_ms = if let Some(exp) = t.lease_expires_at {
                let remaining_ms = (exp - now).num_milliseconds();
                // Infer elapsed time relative to default 30s lease window if metrics not yet populated
                let inferred = (30_000i64 - remaining_ms).max(0) as u64;
                t.metrics.duration_ms.max(inferred)
            } else {
                t.metrics.duration_ms
            };
            if mesh_scheduler::is_straggler(elapsed_ms, median_ms) {
                stragglers.push(t);
            }
        }
    }
    (median_ms, stragglers)
}

async fn list_stragglers(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let (median_ms, stragglers) = compute_stragglers(&state.db, &pool_id).await;
    Json(serde_json::json!({ "median_done_ms": median_ms, "straggler_count": stragglers.len(), "stragglers": stragglers })).into_response()
}

async fn hedge_stragglers(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let (median_ms, stragglers) = compute_stragglers(&state.db, &pool_id).await;
    let mut hedged_ids = Vec::new();
    for mut t in stragglers {
        if t.attempt < t.max_attempts {
            t.status = TaskStatus::Queued;
            t.node_id = None;
            t.lease_expires_at = None;
            t.last_error = Some(format!("speculative hedge triggered (>2x median {median_ms}ms)"));
            let _ = sqlx::query("UPDATE tasks SET status = 'queued', node_id = NULL, lease_expires_at = NULL, task_json = ? WHERE task_id = ?")
                .bind(serde_json::to_string(&t).unwrap())
                .bind(&t.task_id)
                .execute(&state.db)
                .await;
            write_audit(&state.db, &pool_id, "coordinator", "scheduler", "task.hedged", format!("Speculative hedge requeued straggler (>2x median {median_ms}ms)"), Some(t.job_id.clone()), Some(t.task_id.clone())).await;
            hedged_ids.push(t.task_id);
        }
    }
    Json(serde_json::json!({ "median_done_ms": median_ms, "hedged_count": hedged_ids.len(), "hedged_task_ids": hedged_ids })).into_response()
}

/// Content-addressed BLAKE3 blob upload (persisted in SQLite across Owner PC restarts).
async fn put_blob(State(state): State<AppState>, Path(hash): Path<String>, body: Bytes) -> impl IntoResponse {
    let actual = blake3::hash(&body).to_hex().to_string();
    if actual != hash {
        return api_err(StatusCode::BAD_REQUEST, format!("BLAKE3 mismatch: expected {hash}, got {actual}")).into_response();
    }
    let _ = sqlx::query("INSERT OR REPLACE INTO blobs (hash, data) VALUES (?, ?)")
        .bind(&hash)
        .bind(body.as_ref())
        .execute(&state.db)
        .await;
    (StatusCode::CREATED, Json(serde_json::json!({ "hash": hash, "bytes": body.len() }))).into_response()
}

async fn get_blob(State(state): State<AppState>, Path(hash): Path<String>) -> impl IntoResponse {
    match sqlx::query_scalar::<_, Vec<u8>>("SELECT data FROM blobs WHERE hash = ?")
        .bind(&hash)
        .fetch_optional(&state.db)
        .await
    {
        Ok(Some(bytes)) => (StatusCode::OK, [(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response(),
        _ => api_err(StatusCode::NOT_FOUND, "blob not found").into_response(),
    }
}

async fn put_sccache(State(state): State<AppState>, Path(key): Path<String>, body: Bytes) -> impl IntoResponse {
    let len = body.len();
    let _ = sqlx::query("INSERT OR REPLACE INTO sccache_objects (cache_key, data) VALUES (?, ?)")
        .bind(&key)
        .bind(body.as_ref())
        .execute(&state.db)
        .await;
    (StatusCode::CREATED, Json(serde_json::json!({ "key": key, "bytes": len }))).into_response()
}

async fn get_sccache(State(state): State<AppState>, Path(key): Path<String>) -> impl IntoResponse {
    match sqlx::query_scalar::<_, Vec<u8>>("SELECT data FROM sccache_objects WHERE cache_key = ?")
        .bind(&key)
        .fetch_optional(&state.db)
        .await
    {
        Ok(Some(bytes)) => (StatusCode::OK, [(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response(),
        _ => api_err(StatusCode::NOT_FOUND, "cache miss").into_response(),
    }
}

async fn register_vault_object(State(state): State<AppState>, Json(rec): Json<VaultShardRecord>) -> impl IntoResponse {
    let _ = sqlx::query("INSERT OR REPLACE INTO vault_objects (object_id, pool_id, record_json) VALUES (?, ?, ?)")
        .bind(&rec.object_id)
        .bind(&rec.pool_id)
        .bind(serde_json::to_string(&rec).unwrap())
        .execute(&state.db)
        .await;
    (StatusCode::CREATED, Json(rec)).into_response()
}

async fn list_vault_objects(State(state): State<AppState>, Path(pool_id): Path<String>) -> impl IntoResponse {
    let out: Vec<VaultShardRecord> = sqlx::query("SELECT record_json FROM vault_objects WHERE pool_id = ?")
        .bind(&pool_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| serde_json::from_str(&r.get::<String, _>("record_json")).ok())
        .collect();
    Json(out).into_response()
}

async fn put_prefix_cache(State(state): State<AppState>, Json(entry): Json<PrefixCacheEntry>) -> impl IntoResponse {
    let _ = sqlx::query("INSERT OR REPLACE INTO prefix_cache (hash, pool_id, entry_json) VALUES (?, ?, ?)")
        .bind(&entry.hash)
        .bind(&entry.pool_id)
        .bind(serde_json::to_string(&entry).unwrap())
        .execute(&state.db)
        .await;
    (StatusCode::CREATED, Json(entry)).into_response()
}

async fn get_prefix_cache(State(state): State<AppState>, Path(hash): Path<String>) -> impl IntoResponse {
    match sqlx::query("SELECT entry_json FROM prefix_cache WHERE hash = ?").bind(&hash).fetch_optional(&state.db).await {
        Ok(Some(r)) => match serde_json::from_str::<PrefixCacheEntry>(&r.get::<String, _>("entry_json")) {
            Ok(e) => Json(e).into_response(),
            Err(_) => api_err(StatusCode::INTERNAL_SERVER_ERROR, "corrupt entry").into_response(),
        },
        _ => api_err(StatusCode::NOT_FOUND, "prefix cache miss").into_response(),
    }
}

async fn create_training_round(State(state): State<AppState>, Json(req): Json<CreateTrainingRoundRequest>) -> impl IntoResponse {
    let dim = req.initial_weights.len();
    if dim == 0 || req.expected_workers == 0 {
        return api_err(StatusCode::BAD_REQUEST, "initial_weights and expected_workers must be non-empty").into_response();
    }
    let round_id = uuid::Uuid::new_v4().to_string();
    let round = TrainingRoundState {
        round_id: round_id.clone(),
        pool_id: req.pool_id.clone(),
        model_id: req.model_id,
        outer_step: 0,
        expected_workers: req.expected_workers,
        outer_lr: req.outer_lr.unwrap_or(0.7),
        momentum: req.momentum.unwrap_or(0.6),
        weights: req.initial_weights,
        velocity: vec![0.0; dim],
        submitted_workers: Vec::new(),
        pending_grads: Vec::new(),
        status: "collecting".to_string(),
    };
    let _ = sqlx::query("INSERT OR REPLACE INTO training_rounds (round_id, pool_id, round_json) VALUES (?, ?, ?)")
        .bind(&round_id)
        .bind(&req.pool_id)
        .bind(serde_json::to_string(&round).unwrap())
        .execute(&state.db)
        .await;
    let _ = state.event_bus.send((
        req.pool_id,
        serde_json::json!({ "event": "training.round_created", "round_id": round_id }).to_string(),
    ));
    (StatusCode::CREATED, Json(round)).into_response()
}

async fn list_training_rounds(State(state): State<AppState>) -> impl IntoResponse {
    let out: Vec<TrainingRoundState> = sqlx::query("SELECT round_json FROM training_rounds")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| serde_json::from_str(&r.get::<String, _>("round_json")).ok())
        .collect();
    Json(out).into_response()
}

async fn get_training_round(State(state): State<AppState>, Path(round_id): Path<String>) -> impl IntoResponse {
    match sqlx::query_scalar::<_, String>("SELECT round_json FROM training_rounds WHERE round_id = ?")
        .bind(&round_id)
        .fetch_optional(&state.db)
        .await
    {
        Ok(Some(json)) => match serde_json::from_str::<TrainingRoundState>(&json) {
            Ok(r) => Json(r).into_response(),
            Err(_) => api_err(StatusCode::INTERNAL_SERVER_ERROR, "corrupt training round").into_response(),
        },
        _ => api_err(StatusCode::NOT_FOUND, "training round not found").into_response(),
    }
}

async fn submit_pseudo_gradient(
    State(state): State<AppState>,
    Path(round_id): Path<String>,
    Json(req): Json<SubmitPseudoGradientRequest>,
) -> impl IntoResponse {
    let Ok(Some(json)) = sqlx::query_scalar::<_, String>("SELECT round_json FROM training_rounds WHERE round_id = ?")
        .bind(&round_id)
        .fetch_optional(&state.db)
        .await
    else {
        return api_err(StatusCode::NOT_FOUND, "training round not found").into_response();
    };
    let Ok(mut round) = serde_json::from_str::<TrainingRoundState>(&json) else {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, "corrupt training round").into_response();
    };
    if req.pseudo_gradient.len() != round.weights.len() {
        return api_err(StatusCode::BAD_REQUEST, "pseudo_gradient dimension mismatch").into_response();
    }
    round.submitted_workers.push(req.node_id);
    round.pending_grads.push(req.pseudo_gradient);
    if round.pending_grads.len() >= round.expected_workers {
        if let Some((next_w, next_v, _)) = diloco_outer_step(&round.weights, &round.velocity, &round.pending_grads, round.outer_lr, round.momentum) {
            round.weights = next_w;
            round.velocity = next_v;
            round.outer_step += 1;
            round.pending_grads.clear();
            round.submitted_workers.clear();
            round.status = "step_applied".to_string();
        }
    } else {
        round.status = "collecting".to_string();
    }
    let _ = sqlx::query("UPDATE training_rounds SET round_json = ? WHERE round_id = ?")
        .bind(serde_json::to_string(&round).unwrap())
        .bind(&round_id)
        .execute(&state.db)
        .await;
    let _ = state.event_bus.send((
        round.pool_id.clone(),
        serde_json::json!({ "event": "training.updated", "round_id": round_id, "outer_step": round.outer_step, "status": round.status }).to_string(),
    ));
    Json(round).into_response()
}

#[derive(Deserialize)]
struct EventsQuery { pool_id: String }

/// Live WebSocket event stream pushing updates to the unified Owner Dashboard in `<50ms`.
async fn ws_events(ws: WebSocketUpgrade, State(state): State<AppState>, Query(q): Query<EventsQuery>) -> impl IntoResponse {
    ws.on_upgrade(move |mut socket| async move {
        let mut rx = state.event_bus.subscribe();
        while let Ok((pid, payload)) = rx.recv().await {
            if pid == q.pool_id && socket.send(Message::Text(payload)).await.is_err() {
                break;
            }
        }
    })
}

#[derive(Deserialize)]
struct RelayQuery { pool_id: String, node_id: String }

async fn ws_relay(ws: WebSocketUpgrade, State(state): State<AppState>, Query(q): Query<RelayQuery>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_relay_socket(socket, state, q.pool_id, q.node_id))
}

async fn handle_relay_socket(socket: WebSocket, state: AppState, pool_id: String, node_id: String) {
    // Block revoked nodes from relaying frames.
    if let Ok(Some(r)) = sqlx::query("SELECT status FROM nodes WHERE pool_id = ? AND node_id = ?")
        .bind(&pool_id)
        .bind(&node_id)
        .fetch_optional(&state.db)
        .await
    {
        if let Ok(NodeStatus::Revoked) = serde_json::from_str(&r.get::<String, _>("status")) {
            return;
        }
    }
    let (mut sender, mut receiver) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let key = (pool_id.clone(), node_id.clone());
    state.relay_peers.write().await.insert(key.clone(), tx);

    let send_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if sender.send(Message::Text(msg)).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(text) = msg {
            if let Ok(env) = serde_json::from_str::<RelayEnvelope>(&text) {
                if env.pool_id != pool_id || env.from_node_id != node_id {
                    continue;
                }
                let target = state.relay_peers.read().await.get(&(pool_id.clone(), env.to_node_id.clone())).cloned();
                if let Some(target_tx) = target {
                    let _ = target_tx.send(text);
                }
            }
        }
    }
    state.relay_peers.write().await.remove(&key);
    send_task.abort();
}

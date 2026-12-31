use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use mesh_core::{
    BrowserWorkerRegisterRequest, BulkApproveRequest, ClaimTaskRequest, ClaimTaskResponse,
    CompleteTaskRequest, CreateInviteRequest, CreatePoolRequest, CreateTrainingRoundRequest,
    DeviceKind, GpuBackend, Guardrails, HardwareCaps, HeartbeatRequest, JobRequirements,
    JoinRequestPayload, NetMetrics, NodeCard, NodeRole, NodeStatus, PrefixCacheEntry, RunnerKind,
    SplitPolicy, SubmitJobRequest, SubmitPseudoGradientRequest, TaskHeartbeatRequest,
    TelemetrySummary,
};
use mesh_coordinator::{build_router, init_db, reap_expired_leases, AppState};
use mesh_net::{derive_session_key, open_envelope, seal_envelope};
use rand::rngs::OsRng;
use tokio_tungstenite::tungstenite::Message as WsMsg;
use x25519_dalek::{PublicKey, StaticSecret};

async fn spawn_test_coordinator() -> (String, AppState) {
    let db = init_db(":memory:").await.unwrap();
    let state = AppState::new(db, 10, 60);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), state)
}

fn make_card(idx: usize, pool_id: &str, kind: DeviceKind, zone: &str) -> NodeCard {
    let (vram, backend, ram_total, ram_free) = match kind {
        DeviceKind::Desktop => (24_000, GpuBackend::Cuda, 65_536, 48_000),
        DeviceKind::Laptop => (6_000, GpuBackend::Cuda, 16_384, 10_000),
        DeviceKind::LabPc => (0, GpuBackend::Cpu, 16_384, 12_000),
        DeviceKind::Phone | DeviceKind::Tablet => (0, GpuBackend::Cpu, 6_144, 3_000),
        DeviceKind::Browser => (1_024, GpuBackend::Vulkan, 8_192, 4_000),
        DeviceKind::Sbc => (0, GpuBackend::Cpu, 4_096, 2_000),
    };
    NodeCard {
        node_id: format!("node-{idx:04}"),
        display_name: format!("{kind:?}-{idx:04}"),
        pool_id: pool_id.to_string(),
        role: NodeRole::Lab,
        device_kind: kind,
        zone_id: zone.to_string(),
        status: NodeStatus::Online,
        last_seen: Utc::now(),
        caps: HardwareCaps {
            cpu_cores: 8,
            arch: "x86_64".into(),
            os: "linux".into(),
            ram_total_mb: ram_total,
            ram_free_mb: ram_free,
            ssd_quota_mb: 10_000,
            gpu_vendor: "Test".into(),
            gpu_name: "TestGPU".into(),
            vram_free_mb: vram,
            backend,
            encoders: vec![],
            runners: vec![RunnerKind::Wasm, RunnerKind::Blender, RunnerKind::Ffmpeg],
            ram_bandwidth_gbps: 64.0,
        },
        guardrails: Guardrails::default(),
        net: NetMetrics::default(),
        endpoint: None,
    }
}

#[tokio::test]
async fn load_test_200_mixed_devices_work_stealing_and_chaos_recovery() {
    let (base, state) = spawn_test_coordinator().await;
    let client = reqwest::Client::new();

    // 1. Create pool & invite allowing 250 devices
    let pool: serde_json::Value = client
        .post(format!("{base}/api/pools"))
        .json(&CreatePoolRequest {
            name: "Campus-200".into(),
            owner_node_id: "owner-0".into(),
            owner_display_name: Some("Owner".into()),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pool_id = pool["pool_id"].as_str().unwrap().to_string();

    let inv: serde_json::Value = client
        .post(format!("{base}/api/pools/{pool_id}/invites"))
        .json(&CreateInviteRequest {
            ttl_minutes: Some(60),
            default_role: Some(NodeRole::Lab),
            max_uses: Some(250),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let invite_code = inv["code"].as_str().unwrap().to_string();

    // 2. Register 200 heterogeneous nodes: phones, tablets, browsers, lab PCs, laptops, desktops, SBCs
    let kinds = [
        DeviceKind::LabPc,
        DeviceKind::Laptop,
        DeviceKind::Desktop,
        DeviceKind::Phone,
        DeviceKind::Tablet,
        DeviceKind::Browser,
        DeviceKind::Sbc,
    ];
    for i in 0..10 {
        let card = make_card(i, &pool_id, kinds[i % kinds.len()], "lab-cs1");
        let r = client
            .post(format!("{base}/api/join"))
            .json(&JoinRequestPayload {
                invite_code: invite_code.clone(),
                node_card: card,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 201);
    }
    // Bulk approve those 10 pending requests in 1 call
    let bulk: serde_json::Value = client
        .post(format!("{base}/api/pools/{pool_id}/requests/bulk-approve"))
        .json(&BulkApproveRequest {
            role: NodeRole::Lab,
            approver_node_id: "owner-0".into(),
            request_ids: vec![],
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bulk["approved_count"], 10);

    // Heartbeat all 200 mixed devices concurrently in batches
    for batch_start in (0..200).step_by(25) {
        let mut futs = Vec::new();
        for i in batch_start..(batch_start + 25) {
            let c = client.clone();
            let b = base.clone();
            let pid = pool_id.clone();
            let zone = if i < 150 { "lab-cs1" } else { "home-wan" };
            let kind = kinds[i % kinds.len()];
            futs.push(async move {
                c.post(format!("{b}/api/heartbeat"))
                    .json(&HeartbeatRequest {
                        node_card: make_card(i, &pid, kind, zone),
                    })
                    .send()
                    .await
                    .unwrap()
                    .status()
            });
        }
        for st in futures_util::future::join_all(futs).await {
            assert_eq!(st, 200);
        }
    }

    // Also register a zero-install mobile phone worker
    let browser_res = client
        .post(format!("{base}/api/workers/browser/register"))
        .json(&BrowserWorkerRegisterRequest {
            pool_id: pool_id.clone(),
            invite_code: None,
            display_name: "Pixel-Phone".into(),
            device_kind: DeviceKind::Phone,
            zone_id: "mobile".into(),
            cpu_cores: 8,
            ram_mb: 8192,
            has_webgpu: true,
            on_ac_power: true,
            battery_pct: 95,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(browser_res.status(), 201);

    let summary: TelemetrySummary = client
        .get(format!("{base}/api/pools/{pool_id}/telemetry-summary"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(summary.total_nodes, 201);
    assert_eq!(summary.online_nodes, 201);
    assert!(summary.campus_ingress_saved_pct >= 99.0);
    assert!(summary.by_device_kind.contains_key("phone"));
    assert!(summary.by_device_kind.contains_key("browser"));
    assert!(summary.by_device_kind.contains_key("lab_pc"));

    // 3. Submit a 200-frame Blender job -> 20 chunks; claim & complete + chaos expire 1 lease
    let job: serde_json::Value = client
        .post(format!("{base}/api/jobs"))
        .json(&SubmitJobRequest {
            title: "Campus 200-frame render".into(),
            owner_id: "owner-0".into(),
            pool_id: pool_id.clone(),
            runner: RunnerKind::Blender,
            model_id: None,
            input_hashes: vec![],
            params: serde_json::json!({ "frame_start": 1, "frame_end": 200, "chunk_size": 10, "dry_run": true }),
            requirements: JobRequirements::default(),
            priority: 1,
            split_policy: SplitPolicy::FrameRange,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let job_id = job["job"]["job_id"].as_str().unwrap().to_string();
    assert_eq!(job["queued_count"], 20);

    // Node 0 claims a task and renews heartbeat
    let first_claim: ClaimTaskResponse = client
        .post(format!("{base}/api/tasks/claim"))
        .json(&ClaimTaskRequest {
            pool_id: pool_id.clone(),
            node_id: "node-0000".into(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let chaos_task = first_claim.task.unwrap();
    let hb = client
        .post(format!("{base}/api/tasks/{}/heartbeat", chaos_task.task_id))
        .json(&TaskHeartbeatRequest {
            node_id: "node-0000".into(),
            extend_secs: Some(30),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(hb.status(), 200);

    // Simulate laptop lid close on node-0000 by expiring its lease in DB
    let expired = (Utc::now() - chrono::Duration::seconds(5)).to_rfc3339();
    sqlx::query("UPDATE tasks SET lease_expires_at = ? WHERE task_id = ?")
        .bind(&expired)
        .bind(&chaos_task.task_id)
        .execute(&state.db)
        .await
        .unwrap();
    assert_eq!(reap_expired_leases(&state.db).await, 1);

    // Remaining nodes drain ALL 20 tasks cleanly (zero lost tasks!)
    for i in 1..=20 {
        let res: ClaimTaskResponse = client
            .post(format!("{base}/api/tasks/claim"))
            .json(&ClaimTaskRequest {
                pool_id: pool_id.clone(),
                node_id: format!("node-{i:04}"),
            })
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let t = res.task.expect("expected queued task");
        let done = client
            .post(format!("{base}/api/tasks/{}/complete", t.task_id))
            .json(&CompleteTaskRequest {
                node_id: format!("node-{i:04}"),
                output_hashes: vec!["ok".into()],
                metrics: Default::default(),
            })
            .send()
            .await
            .unwrap();
        assert_eq!(done.status(), 200);
    }

    let jstat: serde_json::Value = client
        .get(format!("{base}/api/jobs/{job_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(jstat["status"], "done");
    assert_eq!(jstat["done_count"], 20);

    // 4. Verify CSV audit export
    let csv = client
        .get(format!("{base}/api/pools/{pool_id}/audit/export?format=csv"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(csv.starts_with("timestamp,action,node_id"));
    assert!(csv.contains("task.lease_expired"));
}

#[tokio::test]
async fn e2ee_wss_relay_blobs_sccache_prefix_and_diloco_work_end_to_end() {
    let (base, _state) = spawn_test_coordinator().await;
    let ws_base = base.replace("http://", "ws://");
    let client = reqwest::Client::new();

    // 1. BLAKE3 content-addressed blob store rejects tampering
    let data = b"model-weight-shard-0001".to_vec();
    let good_hash = blake3::hash(&data).to_hex().to_string();
    assert_eq!(
        client.put(format!("{base}/api/blobs/{good_hash}")).body(data.clone()).send().await.unwrap().status(),
        201
    );
    assert_eq!(
        client.put(format!("{base}/api/blobs/0000badhash")).body(data.clone()).send().await.unwrap().status(),
        400
    );
    let fetched = client.get(format!("{base}/api/blobs/{good_hash}")).send().await.unwrap().bytes().await.unwrap();
    assert_eq!(fetched.as_ref(), data.as_slice());

    // 2. sccache & RAG prefix cache
    assert_eq!(client.put(format!("{base}/api/sccache/obj-1")).body(b"compiled-obj".to_vec()).send().await.unwrap().status(), 201);
    assert_eq!(client.get(format!("{base}/api/sccache/obj-1")).send().await.unwrap().bytes().await.unwrap().as_ref(), b"compiled-obj");

    let entry = PrefixCacheEntry {
        hash: "pref-1".into(),
        pool_id: "p1".into(),
        label: "Textbook PDF".into(),
        token_count: 12_400,
        holder_node_id: "lab-1".into(),
        created_at: Utc::now(),
    };
    assert_eq!(client.post(format!("{base}/api/cache/prefix")).json(&entry).send().await.unwrap().status(), 201);
    let got_pref: PrefixCacheEntry = client.get(format!("{base}/api/cache/prefix/pref-1")).send().await.unwrap().json().await.unwrap();
    assert_eq!(got_pref.token_count, 12_400);

    // 3. DiLoCo outer-momentum round updates weights cleanly
    let round: serde_json::Value = client
        .post(format!("{base}/api/training/rounds"))
        .json(&CreateTrainingRoundRequest {
            pool_id: "p1".into(),
            model_id: "lora-demo".into(),
            initial_weights: vec![10.0, 10.0],
            expected_workers: 2,
            outer_lr: Some(0.5),
            momentum: Some(0.5),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rid = round["round_id"].as_str().unwrap();
    let r1: serde_json::Value = client
        .post(format!("{base}/api/training/rounds/{rid}/pseudo-gradient"))
        .json(&SubmitPseudoGradientRequest {
            node_id: "w1".into(),
            pseudo_gradient: vec![2.0, 4.0],
            local_steps: 20,
            local_loss: Some(1.2),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r1["status"], "collecting");
    let r2: serde_json::Value = client
        .post(format!("{base}/api/training/rounds/{rid}/pseudo-gradient"))
        .json(&SubmitPseudoGradientRequest {
            node_id: "w2".into(),
            pseudo_gradient: vec![4.0, 2.0],
            local_steps: 20,
            local_loss: Some(1.1),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r2["status"], "step_applied");
    assert_eq!(r2["outer_step"], 1);
    assert!(r2["weights"][0].as_f64().unwrap() < 10.0);

    // 4. Real E2EE WebSocket relay round-trip (X25519 + AES-256-GCM opaque forwarding)
    let (mut ws_a, _) = tokio_tungstenite::connect_async(format!("{ws_base}/ws/relay?pool_id=p1&node_id=alice")).await.unwrap();
    let (mut ws_b, _) = tokio_tungstenite::connect_async(format!("{ws_base}/ws/relay?pool_id=p1&node_id=bob")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;

    let alice_sk = StaticSecret::random_from_rng(OsRng);
    let alice_pk = PublicKey::from(&alice_sk);
    let bob_sk = StaticSecret::random_from_rng(OsRng);
    let bob_pk = PublicKey::from(&bob_sk);
    let k_ab = derive_session_key(&alice_sk, &bob_pk, "p1");
    let k_ba = derive_session_key(&bob_sk, &alice_pk, "p1");

    let env = seal_envelope(&k_ab, "p1", "alice", "bob", b"secret-tensor-activation").unwrap();
    ws_a.send(WsMsg::Text(serde_json::to_string(&env).unwrap())).await.unwrap();

    let incoming = tokio::time::timeout(Duration::from_secs(3), ws_b.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    if let WsMsg::Text(txt) = incoming {
        assert!(!txt.contains("secret-tensor-activation"));
        let recv_env: mesh_net::RelayEnvelope = serde_json::from_str(&txt).unwrap();
        let plain = open_envelope(&k_ba, &recv_env).unwrap();
        assert_eq!(plain, b"secret-tensor-activation");
    } else {
        panic!("expected text relay envelope");
    }
    let _ = ws_a.close(None).await;
    let _ = ws_b.close(None).await;
}

#[tokio::test]
async fn manifest_registry_straggler_hedging_pause_and_revocation_enforced() {
    let (base, state) = spawn_test_coordinator().await;
    let client = reqwest::Client::new();

    let pool: serde_json::Value = client
        .post(format!("{base}/api/pools"))
        .json(&CreatePoolRequest {
            name: "Audit-Check".into(),
            owner_node_id: "owner".into(),
            owner_display_name: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pool_id = pool["pool_id"].as_str().unwrap().to_string();

    // 1. Register and fetch BLAKE3 BlobManifest
    let manifest = mesh_core::BlobManifest {
        root_blake3: "abc123root".into(),
        total_bytes: 8192,
        chunk_size: 4096,
        encrypted: false,
        erasure: None,
        chunk_hashes: vec!["h1".into(), "h2".into()],
        chunk_holders: std::collections::BTreeMap::new(),
    };
    assert_eq!(
        client
            .post(format!("{base}/api/manifests"))
            .json(&serde_json::json!({ "pool_id": pool_id, "manifest": manifest }))
            .send()
            .await
            .unwrap()
            .status(),
        201
    );
    let got: mesh_core::BlobManifest = client
        .get(format!("{base}/api/manifests/abc123root"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(got.chunk_hashes.len(), 2);

    // 2. Heartbeat a node, then revoke it and verify heartbeat + claim are blocked (403)
    let card = make_card(99, &pool_id, DeviceKind::Laptop, "lab-1");
    assert_eq!(
        client
            .post(format!("{base}/api/heartbeat"))
            .json(&HeartbeatRequest { node_card: card.clone() })
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!("{base}/api/pools/{pool_id}/nodes/{}/revoke", card.node_id))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!("{base}/api/heartbeat"))
            .json(&HeartbeatRequest { node_card: card.clone() })
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/tasks/claim"))
            .json(&ClaimTaskRequest { pool_id: pool_id.clone(), node_id: card.node_id.clone() })
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // 3. Submit 2-task job, test global Lab Admin Pause stops task claiming
    client
        .post(format!("{base}/api/jobs"))
        .json(&SubmitJobRequest {
            title: "Hedge test".into(),
            owner_id: "owner".into(),
            pool_id: pool_id.clone(),
            runner: RunnerKind::Blender,
            model_id: None,
            input_hashes: vec![],
            params: serde_json::json!({ "frame_start": 1, "frame_end": 20, "chunk_size": 10, "dry_run": true }),
            requirements: JobRequirements::default(),
            priority: 1,
            split_policy: SplitPolicy::FrameRange,
        })
        .send()
        .await
        .unwrap();

    client
        .post(format!("{base}/api/pools/{pool_id}/pause"))
        .json(&mesh_core::PoolPauseRequest { paused: true, actor_node_id: "owner".into() })
        .send()
        .await
        .unwrap();
    let paused_claim: ClaimTaskResponse = client
        .post(format!("{base}/api/tasks/claim"))
        .json(&ClaimTaskRequest { pool_id: pool_id.clone(), node_id: "good-node".into() })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(paused_claim.task.is_none());

    client
        .post(format!("{base}/api/pools/{pool_id}/pause"))
        .json(&mesh_core::PoolPauseRequest { paused: false, actor_node_id: "owner".into() })
        .send()
        .await
        .unwrap();

    // Complete task 1 with 100ms duration, lease task 2 with simulated slow elapsed > 2x median
    let t1 = client
        .post(format!("{base}/api/tasks/claim"))
        .json(&ClaimTaskRequest { pool_id: pool_id.clone(), node_id: "fast-node".into() })
        .send()
        .await
        .unwrap()
        .json::<ClaimTaskResponse>()
        .await
        .unwrap()
        .task
        .unwrap();
    client
        .post(format!("{base}/api/tasks/{}/complete", t1.task_id))
        .json(&CompleteTaskRequest {
            node_id: "fast-node".into(),
            output_hashes: vec!["ok".into()],
            metrics: mesh_core::TaskMetrics { duration_ms: 100, ..Default::default() },
        })
        .send()
        .await
        .unwrap();

    let t2 = client
        .post(format!("{base}/api/tasks/claim"))
        .json(&ClaimTaskRequest { pool_id: pool_id.clone(), node_id: "slow-node".into() })
        .send()
        .await
        .unwrap()
        .json::<ClaimTaskResponse>()
        .await
        .unwrap()
        .task
        .unwrap();
    // Mark task 2 as having run for 5000ms (>2x 100ms median)
    let mut slow_t2 = t2.clone();
    slow_t2.metrics.duration_ms = 5000;
    sqlx::query("UPDATE tasks SET task_json = ? WHERE task_id = ?")
        .bind(serde_json::to_string(&slow_t2).unwrap())
        .bind(&t2.task_id)
        .execute(&state.db)
        .await
        .unwrap();

    let hedge: serde_json::Value = client
        .post(format!("{base}/api/pools/{pool_id}/hedge-stragglers"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hedge["hedged_count"], 1);
    assert_eq!(hedge["hedged_task_ids"][0], t2.task_id);
}

#[tokio::test]
async fn dynamic_pairing_reject_and_battery_pause_resume_completes_task() {
    let (base, _state) = spawn_test_coordinator().await;
    let client = reqwest::Client::new();

    // 1. Owner creates pool & generates pairing code
    let pool: serde_json::Value = client
        .post(format!("{base}/api/pools"))
        .json(&CreatePoolRequest {
            name: "PairByCode".into(),
            owner_node_id: "owner-pc".into(),
            owner_display_name: Some("Owner PC".into()),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pool_id = pool["pool_id"].as_str().unwrap().to_string();

    let inv: serde_json::Value = client
        .post(format!("{base}/api/pools/{pool_id}/invites"))
        .json(&CreateInviteRequest {
            ttl_minutes: Some(60),
            default_role: Some(NodeRole::Friend),
            max_uses: Some(10),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let code = inv["code"].as_str().unwrap().to_string();

    // 2. Helper A requests to join -> Owner REJECTS -> Helper A sees "rejected" live
    let req_a: serde_json::Value = client
        .post(format!("{base}/api/join"))
        .json(&JoinRequestPayload {
            invite_code: code.clone(),
            node_card: make_card(1, &pool_id, DeviceKind::Laptop, "home"),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rid_a = req_a["request_id"].as_str().unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/pools/{pool_id}/requests/{rid_a}/reject"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let status_a: serde_json::Value = client
        .get(format!("{base}/api/join/{rid_a}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_a["status"], "rejected");

    // 3. Helper B requests to join -> Owner ACCEPTS -> Helper B sees "approved" live
    let req_b: serde_json::Value = client
        .post(format!("{base}/api/join"))
        .json(&JoinRequestPayload {
            invite_code: code,
            node_card: make_card(2, &pool_id, DeviceKind::Laptop, "home"),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rid_b = req_b["request_id"].as_str().unwrap();
    client
        .post(format!("{base}/api/pools/{pool_id}/requests/{rid_b}/approve"))
        .json(&mesh_core::ApproveJoinRequest {
            role: NodeRole::Friend,
            approver_node_id: "owner-pc".into(),
        })
        .send()
        .await
        .unwrap();
    let status_b: serde_json::Value = client
        .get(format!("{base}/api/join/{rid_b}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_b["status"], "approved");

    // 4. Owner submits 3-chunk task
    let job: serde_json::Value = client
        .post(format!("{base}/api/jobs"))
        .json(&SubmitJobRequest {
            title: "Battery-Resilient Render".into(),
            owner_id: "owner-pc".into(),
            pool_id: pool_id.clone(),
            runner: RunnerKind::Blender,
            model_id: None,
            input_hashes: vec![],
            params: serde_json::json!({ "frame_start": 1, "frame_end": 30, "chunk_size": 10, "dry_run": true }),
            requirements: JobRequirements::default(),
            priority: 1,
            split_policy: SplitPolicy::FrameRange,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let job_id = job["job"]["job_id"].as_str().unwrap();

    // 5. Simulate Helper B hitting LOW BATTERY 5 TIMES IN A ROW (> max_attempts=3!)
    //    Because paused_by_guardrail=true, task MUST keep requeuing and NEVER permanently fail!
    for round in 0..5 {
        let claim: ClaimTaskResponse = client
            .post(format!("{base}/api/tasks/claim"))
            .json(&ClaimTaskRequest {
                pool_id: pool_id.clone(),
                node_id: "node-0002".into(),
            })
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let t = claim.task.expect("task must stay queued across battery pauses");
        client
            .post(format!("{base}/api/tasks/{}/fail", t.task_id))
            .json(&mesh_core::FailTaskRequest {
                node_id: "node-0002".into(),
                error: format!("paused_dynamic: battery low round {round}"),
                retryable: true,
                paused_by_guardrail: true,
            })
            .send()
            .await
            .unwrap();
    }

    // 6. Helper B plugs in charger (80%) -> resumes and completes ALL 3 chunks cleanly!
    for _ in 0..3 {
        let claim: ClaimTaskResponse = client
            .post(format!("{base}/api/tasks/claim"))
            .json(&ClaimTaskRequest {
                pool_id: pool_id.clone(),
                node_id: "node-0002".into(),
            })
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let t = claim.task.expect("expected remaining chunk");
        client
            .post(format!("{base}/api/tasks/{}/complete", t.task_id))
            .json(&CompleteTaskRequest {
                node_id: "node-0002".into(),
                output_hashes: vec!["ok".into()],
                metrics: Default::default(),
            })
            .send()
            .await
            .unwrap();
    }

    let jstat: serde_json::Value = client
        .get(format!("{base}/api/jobs/{job_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(jstat["status"], "done");
    assert_eq!(jstat["done_count"], 3);
    assert_eq!(jstat["failed_count"], 0);
}

#[tokio::test]
async fn sqlite_persistence_checkpoints_and_helper_handover_work() {
    let db_path = std::env::temp_dir().join(format!("meshpool_persist_{}.db", uuid::Uuid::new_v4()));
    let db_str = db_path.to_str().unwrap().to_string();

    // Instance 1: store blob, sccache, and training round, then drop coordinator completely!
    let blob_data = b"persistent-model-chunk-123".to_vec();
    let blob_hash = blake3::hash(&blob_data).to_hex().to_string();
    let round_id: String;
    {
        let db = init_db(&db_str).await.unwrap();
        let state = AppState::new(db, 10, 60);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move { let _ = axum::serve(listener, build_router(state)).await; });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        assert_eq!(client.put(format!("{base}/api/blobs/{blob_hash}")).body(blob_data.clone()).send().await.unwrap().status(), 201);
        assert_eq!(client.put(format!("{base}/api/sccache/k1")).body(b"sccache-val".to_vec()).send().await.unwrap().status(), 201);
        let tr: serde_json::Value = client
            .post(format!("{base}/api/training/rounds"))
            .json(&CreateTrainingRoundRequest {
                pool_id: "p-pers".into(),
                model_id: "nexus-3b-lora".into(),
                initial_weights: vec![1.0, 2.0],
                expected_workers: 2,
                outer_lr: Some(0.5),
                momentum: Some(0.5),
            })
            .send().await.unwrap().json().await.unwrap();
        round_id = tr["round_id"].as_str().unwrap().to_string();
        srv.abort();
    }

    // Instance 2: brand new AppState reopens SAME SQLite file -> all data survives restart!
    let db2 = init_db(&db_str).await.unwrap();
    let state2 = AppState::new(db2, 10, 60);
    let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a2 = l2.local_addr().unwrap();
    tokio::spawn(async move { let _ = axum::serve(l2, build_router(state2)).await; });
    let base2 = format!("http://{a2}");
    let client = reqwest::Client::new();

    assert_eq!(client.get(format!("{base2}/api/blobs/{blob_hash}")).send().await.unwrap().bytes().await.unwrap().as_ref(), blob_data.as_slice());
    assert_eq!(client.get(format!("{base2}/api/sccache/k1")).send().await.unwrap().bytes().await.unwrap().as_ref(), b"sccache-val");
    let tr2: serde_json::Value = client.get(format!("{base2}/api/training/rounds/{round_id}")).send().await.unwrap().json().await.unwrap();
    assert_eq!(tr2["model_id"], "nexus-3b-lora");

    // Verify checkpoint + helper handover (Helper A pauses -> Helper B gets task first!)
    client.post(format!("{base2}/api/jobs")).json(&SubmitJobRequest {
        title: "Handover job".into(),
        owner_id: "owner".into(),
        pool_id: "p-ho".into(),
        runner: RunnerKind::Blender,
        model_id: None,
        input_hashes: vec![],
        params: serde_json::json!({"frame_start": 1, "frame_end": 10, "chunk_size": 10, "dry_run": true}),
        requirements: JobRequirements::default(),
        priority: 1,
        split_policy: SplitPolicy::FrameRange,
    }).send().await.unwrap();

    let ta = client.post(format!("{base2}/api/tasks/claim")).json(&ClaimTaskRequest { pool_id: "p-ho".into(), node_id: "helper-a".into() }).send().await.unwrap().json::<ClaimTaskResponse>().await.unwrap().task.unwrap();
    client.post(format!("{base2}/api/tasks/{}/checkpoint", ta.task_id)).json(&mesh_core::TaskCheckpointRequest {
        node_id: "helper-a".into(),
        checkpoint: serde_json::json!({ "last_frame": 6 }),
    }).send().await.unwrap().error_for_status().unwrap();
    client.post(format!("{base2}/api/tasks/{}/fail", ta.task_id)).json(&mesh_core::FailTaskRequest {
        node_id: "helper-a".into(),
        error: "low battery".into(),
        retryable: true,
        paused_by_guardrail: true,
    }).send().await.unwrap();

    // Helper B picks up the EXACT task WITH its saved checkpoint!
    let tb = client.post(format!("{base2}/api/tasks/claim")).json(&ClaimTaskRequest { pool_id: "p-ho".into(), node_id: "helper-b".into() }).send().await.unwrap().json::<ClaimTaskResponse>().await.unwrap().task.unwrap();
    assert_eq!(tb.task_id, ta.task_id);
    assert_eq!(tb.checkpoint.unwrap()["last_frame"], 6);

    let _ = std::fs::remove_file(&db_path);
}

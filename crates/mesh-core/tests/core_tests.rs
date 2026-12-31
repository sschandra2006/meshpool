use mesh_core::{
    recommend_frontier_model, GpuBackend, Guardrails, HardwareCaps, HardwareTier, NetMetrics,
    NodeCard, NodeIdentity, NodeRole, NodeStatus, RunnerKind, SignedCapabilityToken,
};
use chrono::Utc;

fn make_node(id: &str, zone: &str, vram_mb: u64, ram_free_mb: u64, backend: GpuBackend) -> NodeCard {
    NodeCard {
        node_id: id.to_string(),
        display_name: id.to_string(),
        pool_id: "pool-1".to_string(),
        role: NodeRole::Friend,
        device_kind: mesh_core::DeviceKind::Laptop,
        zone_id: zone.to_string(),
        status: NodeStatus::Online,
        last_seen: Utc::now(),
        caps: HardwareCaps {
            cpu_cores: 8,
            arch: "x86_64".to_string(),
            os: "windows".to_string(),
            ram_total_mb: 16_384,
            ram_free_mb,
            ssd_quota_mb: 20_480,
            gpu_vendor: "NVIDIA".to_string(),
            gpu_name: "RTX".to_string(),
            vram_free_mb: vram_mb,
            backend,
            encoders: vec!["h264_nvenc".to_string()],
            runners: vec![RunnerKind::LlmServe, RunnerKind::Ffmpeg, RunnerKind::Blender],
            ram_bandwidth_gbps: 64.0,
        },
        guardrails: Guardrails::default(),
        net: NetMetrics::default(),
        endpoint: None,
    }
}

#[test]
fn capability_token_sign_verify_and_reject_tamper() {
    let issuer = NodeIdentity::generate();
    let worker = NodeIdentity::generate();
    let token = SignedCapabilityToken::issue(
        &issuer,
        "task-1".to_string(),
        "job-1".to_string(),
        "pool-1".to_string(),
        worker.node_id(),
        RunnerKind::Blender,
        60,
        70,
        4096,
        300,
    )
    .unwrap();

    token
        .verify_for(&worker.node_id(), RunnerKind::Blender, Some(&issuer.node_id()))
        .unwrap();

    // Wrong runner rejected
    assert!(token
        .verify_for(&worker.node_id(), RunnerKind::Ffmpeg, Some(&issuer.node_id()))
        .is_err());

    // Wrong node rejected
    assert!(token
        .verify_for(&issuer.node_id(), RunnerKind::Blender, Some(&issuer.node_id()))
        .is_err());

    // Tampered payload rejected
    let mut bad = token.clone();
    bad.claims.max_cpu_pct = 100;
    assert!(bad
        .verify_for(&worker.node_id(), RunnerKind::Blender, Some(&issuer.node_id()))
        .is_err());
}

#[test]
fn model_ladder_scales_from_three_laptops_to_lab_lan() {
    // 3 friends' laptops (~8 GB VRAM + 8 GB free RAM each) -> ~36 GB usable -> Qwen4-35B-A3B
    let friends = vec![
        make_node("a", "home-1", 8_192, 8_192, GpuBackend::Cuda),
        make_node("b", "home-2", 8_192, 8_192, GpuBackend::Cuda),
        make_node("c", "home-3", 8_192, 8_192, GpuBackend::Cuda),
    ];
    let rec = recommend_frontier_model(&friends);
    assert_eq!(rec.recommended.display_name, "Qwen4-35B-A3B");

    // 15 PCs in one lab LAN zone (~12 GB usable each -> ~180 GB) -> GLM-5.3-Flash
    let lab: Vec<NodeCard> = (0..15)
        .map(|i| make_node(&format!("lab-{i}"), "lab-cs1", 0, 19_000, GpuBackend::Cpu))
        .collect();
    let rec_lab = recommend_frontier_model(&lab);
    assert_eq!(rec_lab.recommended.display_name, "GLM-5.3-Flash");
    assert_eq!(rec_lab.best_lan_zone.as_deref(), Some("lab-cs1"));

    // Tier classification
    let mut weak = make_node("w0", "lab-cs1", 0, 2_000, GpuBackend::Cpu);
    weak.caps.ram_total_mb = 6_000;
    weak.caps.gpu_name = "Basic VGA".to_string();
    assert_eq!(weak.tier(), HardwareTier::Tier0);
    assert_eq!(make_node("w1", "lab-cs1", 0, 4_000, GpuBackend::Cpu).tier(), HardwareTier::Tier1);
    assert_eq!(make_node("g", "lab-cs1", 8_000, 8_000, GpuBackend::Cuda).tier(), HardwareTier::Tier2);
    assert_eq!(make_node("b", "lab-cs1", 24_000, 16_000, GpuBackend::Cuda).tier(), HardwareTier::Tier3);
}

#[test]
fn toploc_activation_proof_verifies_and_rejects_tamper() {
    let acts = vec![0.12_f32, -4.5, 0.03, 9.25, -0.7, 2.1, 0.01];
    let proof = mesh_core::ActivationProof::compute(12, 5, &acts, 3);
    assert_eq!(proof.top_k.len(), 3);
    assert!(proof.verify_against(&acts, 2));

    // Slightly drifted float within tolerance passes
    let mut near = acts.clone();
    near[3] = 9.251;
    assert!(proof.verify_against(&near, 2));

    // Manipulated activation fails verification
    let mut tampered = acts.clone();
    tampered[3] = 1.0;
    assert!(!proof.verify_against(&tampered, 2));

    // Tampered proof hash fails verification
    let mut bad_proof = proof.clone();
    bad_proof.proof_blake3 = "0000".repeat(16);
    assert!(!bad_proof.verify_against(&acts, 2));
}

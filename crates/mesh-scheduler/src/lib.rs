use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use mesh_core::{JobSpec, NodeCard, NodeStatus, RunnerKind, SplitPolicy, TaskLease, TaskMetrics, TaskStatus};
use serde::{Deserialize, Serialize};

/// A planned LLM layer assignment across nodes, prioritizing same-LAN packing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerAssignment {
    pub node_id: String,
    pub display_name: String,
    pub zone_id: String,
    pub layer_start: u32,
    pub layer_end: u32,
    pub weight_share: f32,
    pub estimated_memory_mb: u64,
    pub is_same_primary_zone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerSplitPlan {
    pub total_layers: u32,
    pub primary_zone: String,
    pub crosses_wan: bool,
    pub assignments: Vec<LayerAssignment>,
}

/// Zone-aware Halda-style layer splitter:
/// 1. Picks the LAN zone with the largest usable LLM memory pool.
/// 2. Packs layers inside that LAN zone first (~0.3 ms hops) before crossing WAN (~30–60 ms).
/// 3. Weights layers by usable memory + RAM bandwidth bonus.
pub fn plan_llm_layers(nodes: &[NodeCard], total_layers: u32, required_memory_mb: u64) -> Option<LayerSplitPlan> {
    let eligible: Vec<&NodeCard> = nodes
        .iter()
        .filter(|n| {
            matches!(n.status, NodeStatus::Online | NodeStatus::Busy)
                && !n.guardrails.snoozed
                && n.caps.usable_llm_memory_mb() >= 1_024
        })
        .collect();
    if eligible.is_empty() || total_layers == 0 {
        return None;
    }

    let mut zone_totals: BTreeMap<&str, u64> = BTreeMap::new();
    for n in &eligible {
        *zone_totals.entry(n.zone_id.as_str()).or_insert(0) += n.caps.usable_llm_memory_mb();
    }
    let primary_zone = zone_totals
        .into_iter()
        .max_by_key(|(_, mem)| *mem)
        .map(|(z, _)| z.to_string())?;

    let mut primary_nodes: Vec<&NodeCard> = eligible
        .iter()
        .copied()
        .filter(|n| n.zone_id == primary_zone)
        .collect();
    let mut wan_nodes: Vec<&NodeCard> = eligible
        .iter()
        .copied()
        .filter(|n| n.zone_id != primary_zone)
        .collect();

    primary_nodes.sort_by_key(|n| std::cmp::Reverse(n.caps.usable_llm_memory_mb()));
    wan_nodes.sort_by_key(|n| std::cmp::Reverse(n.caps.usable_llm_memory_mb()));

    let mut selected = primary_nodes;
    let mut accum_mem: u64 = selected.iter().map(|n| n.caps.usable_llm_memory_mb()).sum();
    let mut crosses_wan = false;
    if accum_mem < required_memory_mb {
        for n in wan_nodes {
            accum_mem += n.caps.usable_llm_memory_mb();
            selected.push(n);
            crosses_wan = true;
            if accum_mem >= required_memory_mb {
                break;
            }
        }
    }

    let scores: Vec<f64> = selected
        .iter()
        .map(|n| {
            let mem = n.caps.usable_llm_memory_mb() as f64;
            let bw_bonus = (n.caps.ram_bandwidth_gbps.max(16.0) as f64 / 64.0).clamp(0.7, 2.0);
            let wan_penalty = if n.zone_id == primary_zone { 1.0 } else { 0.85 };
            mem * bw_bonus * wan_penalty
        })
        .collect();
    let total_score: f64 = scores.iter().sum::<f64>().max(1.0);

    let mut assignments = Vec::new();
    let mut cursor = 0u32;
    for (idx, node) in selected.iter().enumerate() {
        let remaining_layers = total_layers.saturating_sub(cursor);
        let layers_for_node = if idx + 1 == selected.len() {
            remaining_layers
        } else {
            let raw = ((scores[idx] / total_score) * total_layers as f64).round() as u32;
            let max_allowed = remaining_layers.saturating_sub((selected.len() - idx - 1) as u32);
            raw.max(1).min(max_allowed.max(1))
        };
        let end = (cursor + layers_for_node).min(total_layers);
        if end > cursor {
            assignments.push(LayerAssignment {
                node_id: node.node_id.clone(),
                display_name: node.display_name.clone(),
                zone_id: node.zone_id.clone(),
                layer_start: cursor,
                layer_end: end,
                weight_share: ((scores[idx] / total_score) * 100.0).round() as f32 / 100.0,
                estimated_memory_mb: node.caps.usable_llm_memory_mb(),
                is_same_primary_zone: node.zone_id == primary_zone,
            });
            cursor = end;
        }
    }

    Some(LayerSplitPlan {
        total_layers,
        primary_zone,
        crosses_wan,
        assignments,
    })
}

/// Split a `JobSpec` into work-stealing `TaskLease` chunks for batch runners.
pub fn split_job_into_tasks(job: &JobSpec) -> Vec<TaskLease> {
    let mut tasks = Vec::new();

    match (job.runner, job.split_policy) {
        (RunnerKind::Blender, SplitPolicy::Auto | SplitPolicy::FrameRange) => {
            let start = job.params.get("frame_start").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
            let end = job.params.get("frame_end").and_then(|v| v.as_u64()).unwrap_or(start as u64) as u32;
            let chunk = job.params.get("chunk_size").and_then(|v| v.as_u64()).unwrap_or(10).max(1) as u32;
            let mut cur = start;
            while cur <= end {
                let hi = (cur + chunk - 1).min(end);
                tasks.push(new_queued_task(
                    job,
                    serde_json::json!({
                        "frame_start": cur,
                        "frame_end": hi,
                        "blend_file": job.params.get("blend_file").cloned().unwrap_or(serde_json::Value::Null),
                        "output_pattern": job.params.get("output_pattern").cloned().unwrap_or(serde_json::Value::Null),
                        "dry_run": job.params.get("dry_run").cloned().unwrap_or(serde_json::json!(false)),
                    }),
                ));
                cur = hi + 1;
            }
        }
        (RunnerKind::Ffmpeg, SplitPolicy::Auto | SplitPolicy::TimeSegments) => {
            let duration_s = job.params.get("duration_secs").and_then(|v| v.as_u64()).unwrap_or(60);
            let seg_s = job.params.get("segment_secs").and_then(|v| v.as_u64()).unwrap_or(15).max(5);
            let mut cur = 0u64;
            while cur < duration_s {
                let len = seg_s.min(duration_s - cur);
                tasks.push(new_queued_task(
                    job,
                    serde_json::json!({
                        "start_secs": cur,
                        "duration_secs": len,
                        "input_path": job.params.get("input_path").cloned().unwrap_or(serde_json::Value::Null),
                        "output_path": job.params.get("output_path").cloned().unwrap_or(serde_json::Value::Null),
                        "codec": job.params.get("codec").cloned().unwrap_or(serde_json::json!("libx264")),
                        "dry_run": job.params.get("dry_run").cloned().unwrap_or(serde_json::json!(false)),
                    }),
                ));
                cur += len;
            }
        }
        _ => {
            tasks.push(new_queued_task(job, job.params.clone()));
        }
    }

    if tasks.is_empty() {
        tasks.push(new_queued_task(job, job.params.clone()));
    }
    tasks
}

fn new_queued_task(job: &JobSpec, payload: serde_json::Value) -> TaskLease {
    TaskLease {
        task_id: uuid::Uuid::new_v4().to_string(),
        job_id: job.job_id.clone(),
        pool_id: job.pool_id.clone(),
        node_id: None,
        runner: job.runner,
        payload,
        checkpoint: None,
        last_paused_node_id: None,
        capability_token: None,
        lease_expires_at: None,
        attempt: 0,
        max_attempts: 3,
        status: TaskStatus::Queued,
        output_hashes: Vec::new(),
        metrics: TaskMetrics::default(),
        last_error: None,
    }
}

/// Returns true if a leased/running task has expired (e.g., laptop lid closed mid-render).
pub fn is_lease_expired(task: &TaskLease, now: DateTime<Utc>) -> bool {
    if !matches!(task.status, TaskStatus::Leased | TaskStatus::Running) {
        return false;
    }
    match task.lease_expires_at {
        Some(exp) => now >= exp,
        None => false,
    }
}

/// Detect whether an active task looks like a straggler eligible for speculative hedging.
pub fn is_straggler(elapsed_ms: u64, median_peer_ms: u64) -> bool {
    median_peer_ms > 0 && elapsed_ms > median_peer_ms.saturating_mul(2)
}

/// DiLoCo Nesterov outer-momentum update step (Theorem 7).
/// Averages worker pseudo-gradients `Δ_k = θ - θ_k^(H)` and updates global weights & velocity.
/// Returns `(next_weights, next_velocity, mean_pseudo_gradient)`.
pub fn diloco_outer_step(
    global_weights: &[f64],
    velocity: &[f64],
    pseudo_gradients: &[Vec<f64>],
    outer_lr: f64,
    momentum: f64,
) -> Option<(Vec<f64>, Vec<f64>, Vec<f64>)> {
    if global_weights.is_empty() || pseudo_gradients.is_empty() {
        return None;
    }
    let dim = global_weights.len();
    if velocity.len() != dim || pseudo_gradients.iter().any(|g| g.len() != dim) {
        return None;
    }
    let k = pseudo_gradients.len() as f64;
    let mut avg_g = vec![0.0; dim];
    for g in pseudo_gradients {
        for d in 0..dim {
            avg_g[d] += g[d];
        }
    }
    for val in &mut avg_g {
        *val /= k;
    }

    let mut next_v = vec![0.0; dim];
    let mut next_w = vec![0.0; dim];
    for d in 0..dim {
        next_v[d] = momentum * velocity[d] + avg_g[d];
        next_w[d] = global_weights[d] - outer_lr * (momentum * next_v[d] + avg_g[d]);
    }
    Some((next_w, next_v, avg_g))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::{GpuBackend, Guardrails, HardwareCaps, JobRequirements, NetMetrics, NodeRole};

    fn node(id: &str, zone: &str, vram: u64, ram_free: u64) -> NodeCard {
        NodeCard {
            node_id: id.into(),
            display_name: id.into(),
            pool_id: "p1".into(),
            role: NodeRole::Lab,
            device_kind: mesh_core::DeviceKind::LabPc,
            zone_id: zone.into(),
            status: NodeStatus::Online,
            last_seen: Utc::now(),
            caps: HardwareCaps {
                cpu_cores: 8,
                arch: "x86_64".into(),
                os: "linux".into(),
                ram_total_mb: 16_384,
                ram_free_mb: ram_free,
                ssd_quota_mb: 10_000,
                gpu_vendor: "NVIDIA".into(),
                gpu_name: "RTX".into(),
                vram_free_mb: vram,
                backend: if vram > 0 { GpuBackend::Cuda } else { GpuBackend::Cpu },
                encoders: vec![],
                runners: vec![RunnerKind::LlmServe],
                ram_bandwidth_gbps: 64.0,
            },
            guardrails: Guardrails::default(),
            net: NetMetrics::default(),
            endpoint: None,
        }
    }

    #[test]
    fn zone_aware_layer_split_stays_in_lan_when_sufficient() {
        let nodes = vec![
            node("lab-1", "lab-cs1", 12_000, 12_000),
            node("lab-2", "lab-cs1", 12_000, 12_000),
            node("wan-1", "home", 8_000, 8_000),
        ];
        let plan = plan_llm_layers(&nodes, 40, 24_000).unwrap();
        assert_eq!(plan.primary_zone, "lab-cs1");
        assert!(!plan.crosses_wan);
        let covered: u32 = plan.assignments.iter().map(|a| a.layer_end - a.layer_start).sum();
        assert_eq!(covered, 40);
    }

    #[test]
    fn blender_job_splits_into_frame_chunks() {
        let job = JobSpec {
            job_id: "j1".into(),
            title: "Demo render".into(),
            owner_id: "owner".into(),
            pool_id: "p1".into(),
            runner: RunnerKind::Blender,
            model_id: None,
            input_hashes: vec![],
            params: serde_json::json!({"frame_start": 1, "frame_end": 100, "chunk_size": 25}),
            requirements: JobRequirements::default(),
            priority: 1,
            split_policy: SplitPolicy::FrameRange,
            created_at: Utc::now(),
        };
        let tasks = split_job_into_tasks(&job);
        assert_eq!(tasks.len(), 4);
        assert_eq!(tasks[0].payload["frame_start"], 1);
        assert_eq!(tasks[3].payload["frame_end"], 100);
    }

    #[test]
    fn diloco_outer_momentum_converges_on_heterogeneous_quadratic() {
        let optima = [vec![2.0, -3.0, 1.0], vec![4.0, 1.0, -1.0], vec![0.0, 5.0, 3.0]];
        let w_star = vec![2.0, 1.0, 1.0];
        let mut theta = vec![10.0, -10.0, 8.0];
        let mut vel = vec![0.0; 3];
        let dist = |a: &[f64], b: &[f64]| -> f64 {
            a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>().sqrt()
        };
        let init_dist = dist(&theta, &w_star);
        for _ in 0..20 {
            let mut pgs = Vec::new();
            for opt in &optima {
                let mut tk = theta.clone();
                for _ in 0..15 {
                    for d in 0..3 {
                        tk[d] -= 0.05 * (tk[d] - opt[d]);
                    }
                }
                pgs.push((0..3).map(|d| theta[d] - tk[d]).collect());
            }
            let (nw, nv, _) = diloco_outer_step(&theta, &vel, &pgs, 0.7, 0.6).unwrap();
            theta = nw;
            vel = nv;
        }
        assert!(dist(&theta, &w_star) < init_dist * 0.01);
    }
}

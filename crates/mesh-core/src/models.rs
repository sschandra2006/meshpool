use serde::{Deserialize, Serialize};

use crate::NodeCard;

/// Frontier open-weight model ladder matching IMPLEMENTATION_PLAN.md Section 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontierModelProfile {
    pub id: String,
    pub display_name: String,
    pub license: String,
    pub total_params: String,
    pub active_params: String,
    pub quant_label: String,
    pub min_memory_gb: u64,
    pub recommended_memory_gb: u64,
    pub strengths: String,
    pub expected_speed_note: String,
    pub prefer_same_lan: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRecommendation {
    pub online_nodes: usize,
    pub pooled_usable_memory_mb: u64,
    pub pooled_usable_memory_gb: f64,
    pub best_lan_zone: Option<String>,
    pub best_lan_zone_memory_gb: f64,
    pub recommended: FrontierModelProfile,
    pub fallback_cloud_available: bool,
    pub reason: String,
    pub all_tiers: Vec<FrontierModelProfile>,
}

pub fn frontier_model_catalog() -> Vec<FrontierModelProfile> {
    vec![
        FrontierModelProfile {
            id: "qwen3-8b-q4_k_m".to_string(),
            display_name: "Qwen Local 8B (Single-Node Fallback)".to_string(),
            license: "Apache 2.0".to_string(),
            total_params: "8B".to_string(),
            active_params: "8B".to_string(),
            quant_label: "Q4_K_M".to_string(),
            min_memory_gb: 6,
            recommended_memory_gb: 10,
            strengths: "Fast local coding, chat & summarization on 1–2 laptops".to_string(),
            expected_speed_note: "Fast interactive (~15–45 tok/s)".to_string(),
            prefer_same_lan: false,
        },
        FrontierModelProfile {
            id: "qwen4-35b-a3b-q4_k_m".to_string(),
            display_name: "Qwen4-35B-A3B".to_string(),
            license: "Apache 2.0".to_string(),
            total_params: "35B".to_string(),
            active_params: "3B".to_string(),
            quant_label: "Q4_K_M".to_string(),
            min_memory_gb: 24,
            recommended_memory_gb: 32,
            strengths: "Multimodal, very fast coding & chat (3B active weights per token)".to_string(),
            expected_speed_note: "Very fast across 3 friends' laptops".to_string(),
            prefer_same_lan: false,
        },
        FrontierModelProfile {
            id: "glm-5.3-flash-iq2".to_string(),
            display_name: "GLM-5.3-Flash".to_string(),
            license: "Open Weights".to_string(),
            total_params: "320B".to_string(),
            active_params: "18B".to_string(),
            quant_label: "Dynamic 1–3-bit GGUF".to_string(),
            min_memory_gb: 110,
            recommended_memory_gb: 140,
            strengths: "Multimodal hybrid linear attention, strong agentic coding".to_string(),
            expected_speed_note: "Great LAN speed on 10–15 × 16 GB PCs".to_string(),
            prefer_same_lan: true,
        },
        FrontierModelProfile {
            id: "kimi-k2.5-ud-tq1_0".to_string(),
            display_name: "Kimi K2.5".to_string(),
            license: "Open Weights".to_string(),
            total_params: "1T".to_string(),
            active_params: "32B".to_string(),
            quant_label: "UD-TQ1_0".to_string(),
            min_memory_gb: 240,
            recommended_memory_gb: 260,
            strengths: "Frontier-class math, logic & coding locally on a lab LAN".to_string(),
            expected_speed_note: "Strong interactive feel on 20–30 × 16 GB PCs over 1 Gbps LAN".to_string(),
            prefer_same_lan: true,
        },
        FrontierModelProfile {
            id: "deepseek-v4.1-flash".to_string(),
            display_name: "DeepSeek-V4.1 Flash".to_string(),
            license: "MIT".to_string(),
            total_params: "552B".to_string(),
            active_params: "8B prefill / 16B decode".to_string(),
            quant_label: "Dynamic Quant".to_string(),
            min_memory_gb: 300,
            recommended_memory_gb: 340,
            strengths: "Asymmetric MoE optimized for fast decoding & reasoning".to_string(),
            expected_speed_note: "Smooth across 25–35 lab PCs on 1 Gbps LAN".to_string(),
            prefer_same_lan: true,
        },
        FrontierModelProfile {
            id: "kimi-k3-ud-iq1_s".to_string(),
            display_name: "Kimi K3".to_string(),
            license: "Open Weights".to_string(),
            total_params: "2.8T".to_string(),
            active_params: "104B".to_string(),
            quant_label: "UD-IQ1_S".to_string(),
            min_memory_gb: 610,
            recommended_memory_gb: 660,
            strengths: "Maximum-scale open-weight research model".to_string(),
            expected_speed_note: "Research demo (~0.3–1.5 tok/s over serial LAN hops)".to_string(),
            prefer_same_lan: true,
        },
    ]
}

/// Automatically select the strongest frontier model that fits the live online pool.
pub fn recommend_frontier_model(nodes: &[NodeCard]) -> ModelRecommendation {
    let online: Vec<&NodeCard> = nodes
        .iter()
        .filter(|n| matches!(n.status, crate::NodeStatus::Online | crate::NodeStatus::Busy) && !n.guardrails.snoozed)
        .collect();

    let total_mb: u64 = online.iter().map(|n| n.caps.usable_llm_memory_mb()).sum();
    let total_gb = (total_mb as f64) / 1024.0;

    let mut zone_mem: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    for n in &online {
        *zone_mem.entry(n.zone_id.clone()).or_insert(0) += n.caps.usable_llm_memory_mb();
    }
    let (best_zone, best_zone_mb) = zone_mem
        .into_iter()
        .max_by_key(|(_, m)| *m)
        .map(|(z, m)| (Some(z), m))
        .unwrap_or((None, 0));
    let best_zone_gb = (best_zone_mb as f64) / 1024.0;

    let catalog = frontier_model_catalog();
    let mut chosen = catalog[0].clone();
    for candidate in &catalog {
        let effective_gb = if candidate.prefer_same_lan && best_zone_gb >= candidate.min_memory_gb as f64 {
            best_zone_gb
        } else {
            total_gb
        };
        if effective_gb >= candidate.min_memory_gb as f64 {
            chosen = candidate.clone();
        }
    }

    let reason = if online.is_empty() {
        "No online un-snoozed nodes; defaulting to single-node local fallback.".to_string()
    } else if chosen.prefer_same_lan && best_zone_gb >= chosen.min_memory_gb as f64 {
        format!(
            "Best LAN zone '{}' provides {:.1} GB usable memory (≥ {} GB required for {}).",
            best_zone.as_deref().unwrap_or("default"),
            best_zone_gb,
            chosen.min_memory_gb,
            chosen.display_name
        )
    } else {
        format!(
            "{} online node(s) provide {:.1} GB pooled usable memory (selecting strongest fit: {}).",
            online.len(),
            total_gb,
            chosen.display_name
        )
    };

    ModelRecommendation {
        online_nodes: online.len(),
        pooled_usable_memory_mb: total_mb,
        pooled_usable_memory_gb: (total_gb * 10.0).round() / 10.0,
        best_lan_zone: best_zone,
        best_lan_zone_memory_gb: (best_zone_gb * 10.0).round() / 10.0,
        recommended: chosen,
        fallback_cloud_available: true,
        reason,
        all_tiers: catalog,
    }
}

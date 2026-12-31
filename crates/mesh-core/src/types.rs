use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Pool membership role assigned when the owner approves a join request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRole {
    Owner,
    Friend,
    Contributor,
    Lab,
}

impl Default for NodeRole {
    fn default() -> Self {
        Self::Friend
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    Pending,
    Online,
    Busy,
    Snoozed,
    Offline,
    Revoked,
}

impl Default for NodeStatus {
    fn default() -> Self {
        Self::Online
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuBackend {
    Cuda,
    Metal,
    Vulkan,
    Cpu,
}

impl Default for GpuBackend {
    fn default() -> Self {
        Self::Cpu
    }
}

/// Automatic hardware tiering so every weak PC pulls weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareTier {
    /// Old/weak PC: 4–8 GB RAM, no dGPU. Seeder, vault, tokenization, OCR, CPU FFmpeg/Blender, Wasm.
    Tier0,
    /// iGPU or 8–16 GB RAM. Small inference, embeddings, Whisper, QSV/AMF video encode.
    Tier1,
    /// RTX / Apple Silicon, 16–64 GB usable. MoE LLM pipeline shards, OptiX/Metal Blender, LoRA.
    Tier2,
    /// 24 GB+ VRAM rig. LLM prefill/coordinator, training aggregator.
    Tier3,
}

impl HardwareTier {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Tier0 => 0,
            Self::Tier1 => 1,
            Self::Tier2 => 2,
            Self::Tier3 => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tier0 => "Tier 0 (Seeder / CPU Worker)",
            Self::Tier1 => "Tier 1 (iGPU / Light AI)",
            Self::Tier2 => "Tier 2 (dGPU / MoE Shard)",
            Self::Tier3 => "Tier 3 (24GB+ Rig / Leader)",
        }
    }
}

/// Explicit typed allowlisted runners (arbitrary shell execution is forbidden by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerKind {
    LlmServe,
    Blender,
    Ffmpeg,
    Wasm,
    Vault,
    TrainDiloco,
    Sccache,
    Docker,
}

impl RunnerKind {
    pub fn is_safe_default(self) -> bool {
        !matches!(self, Self::Docker)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LlmServe => "llm_serve",
            Self::Blender => "blender",
            Self::Ffmpeg => "ffmpeg",
            Self::Wasm => "wasm",
            Self::Vault => "vault",
            Self::TrainDiloco => "train_diloco",
            Self::Sccache => "sccache",
            Self::Docker => "docker",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareCaps {
    pub cpu_cores: u32,
    pub arch: String,
    pub os: String,
    pub ram_total_mb: u64,
    pub ram_free_mb: u64,
    pub ssd_quota_mb: u64,
    pub gpu_vendor: String,
    pub gpu_name: String,
    pub vram_free_mb: u64,
    pub backend: GpuBackend,
    pub encoders: Vec<String>,
    pub runners: Vec<RunnerKind>,
    pub ram_bandwidth_gbps: f32,
}

impl HardwareCaps {
    /// Classify hardware into Tier 0..3 based on VRAM, RAM, and backend.
    pub fn classify_tier(&self) -> HardwareTier {
        if self.vram_free_mb >= 20_000 {
            HardwareTier::Tier3
        } else if self.backend != GpuBackend::Cpu
            && self.vram_free_mb >= 3_500
            && self.ram_total_mb >= 12_000
        {
            HardwareTier::Tier2
        } else if self.ram_total_mb >= 8_000
            && (self.backend != GpuBackend::Cpu
                || self.ram_total_mb >= 12_000
                || self.gpu_name.to_lowercase().contains("intel")
                || self.gpu_name.to_lowercase().contains("radeon")
                || self.gpu_name.to_lowercase().contains("apple"))
        {
            HardwareTier::Tier1
        } else {
            HardwareTier::Tier0
        }
    }

    /// Memory usable for pooled model placement (prioritizes free VRAM + conservative share of free RAM).
    pub fn usable_llm_memory_mb(&self) -> u64 {
        let ram_share = (self.ram_free_mb as f64 * 0.65) as u64;
        match self.backend {
            GpuBackend::Metal => self.vram_free_mb.max(ram_share),
            GpuBackend::Cpu => ram_share,
            GpuBackend::Cuda | GpuBackend::Vulkan => self.vram_free_mb.saturating_add(ram_share / 2),
        }
    }
}

/// Owner-controlled local guardrails (Owner Always Wins invariant).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Guardrails {
    pub ac_only: bool,
    pub min_battery_pct: u8,
    pub idle_only: bool,
    pub idle_threshold_secs: u32,
    pub max_cpu_pct: u8,
    pub max_gpu_pct: u8,
    pub max_temp_c: u8,
    pub max_upload_mbps: u32,
    /// Optional quiet-hours schedule, e.g. "21:00-07:00" or cron expression.
    pub schedule_window: Option<String>,
    /// Explicit local opt-in required for Docker jobs.
    pub allow_docker: bool,
    /// Instant local kill switch / snooze.
    pub snoozed: bool,
}

impl Default for Guardrails {
    fn default() -> Self {
        Self {
            ac_only: true,
            min_battery_pct: 40,
            idle_only: true,
            idle_threshold_secs: 300,
            max_cpu_pct: 70,
            max_gpu_pct: 85,
            max_temp_c: 80,
            max_upload_mbps: 25,
            schedule_window: None,
            allow_docker: false,
            snoozed: false,
        }
    }
}

impl Guardrails {
    /// Stricter defaults recommended for college/university Lab Admin Mode.
    pub fn lab_admin_default() -> Self {
        Self {
            ac_only: true,
            min_battery_pct: 50,
            idle_only: true,
            idle_threshold_secs: 300,
            max_cpu_pct: 60,
            max_gpu_pct: 80,
            max_temp_c: 78,
            max_upload_mbps: 20,
            schedule_window: Some("21:00-07:00".to_string()),
            allow_docker: false,
            snoozed: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetMetrics {
    pub public_ip_hash: String,
    pub rtt_ms_map: BTreeMap<String, f32>,
    pub up_mbps: f32,
    pub down_mbps: f32,
    pub relay_only: bool,
}

/// Universal device class so laptops, PCs, lab machines, phones, tablets,
/// browsers, and SBCs (e.g. Raspberry Pi) all join and contribute cleanly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Desktop,
    Laptop,
    LabPc,
    Phone,
    Tablet,
    Browser,
    Sbc,
}

impl Default for DeviceKind {
    fn default() -> Self {
        Self::Laptop
    }
}

impl DeviceKind {
    pub fn estimated_active_watts(self, tier: HardwareTier) -> f32 {
        match (self, tier) {
            (Self::Phone | Self::Tablet, _) => 4.5,
            (Self::Browser, _) => 12.0,
            (Self::Sbc, _) => 6.0,
            (_, HardwareTier::Tier0) => 45.0,
            (_, HardwareTier::Tier1) => 65.0,
            (_, HardwareTier::Tier2) => 165.0,
            (_, HardwareTier::Tier3) => 310.0,
        }
    }
}

/// Canonical node descriptor advertised to the coordinator and pool peers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeCard {
    /// Hex-encoded Ed25519 public key.
    pub node_id: String,
    pub display_name: String,
    pub pool_id: String,
    pub role: NodeRole,
    #[serde(default)]
    pub device_kind: DeviceKind,
    pub zone_id: String,
    pub status: NodeStatus,
    pub last_seen: DateTime<Utc>,
    pub caps: HardwareCaps,
    pub guardrails: Guardrails,
    pub net: NetMetrics,
    /// Optional local/LAN endpoint used for direct encrypted peer transport.
    pub endpoint: Option<String>,
}

impl NodeCard {
    pub fn tier(&self) -> HardwareTier {
        self.caps.classify_tier()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitPolicy {
    Auto,
    FrameRange,
    TimeSegments,
    LayerPipeline,
    SingleNode,
}

impl Default for SplitPolicy {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRequirements {
    pub min_tier: HardwareTier,
    pub min_vram_mb: u64,
    pub min_ram_mb: u64,
    pub prefer_zone: Option<String>,
}

impl Default for JobRequirements {
    fn default() -> Self {
        Self {
            min_tier: HardwareTier::Tier0,
            min_vram_mb: 0,
            min_ram_mb: 512,
            prefer_zone: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpec {
    pub job_id: String,
    pub title: String,
    pub owner_id: String,
    pub pool_id: String,
    pub runner: RunnerKind,
    pub model_id: Option<String>,
    pub input_hashes: Vec<String>,
    /// Typed runner parameters (e.g., frame_start, frame_end, codec, preset, segment_secs).
    #[serde(default)]
    pub params: serde_json::Value,
    pub requirements: JobRequirements,
    pub priority: i32,
    pub split_policy: SplitPolicy,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Leased,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskMetrics {
    pub duration_ms: u64,
    pub peak_ram_mb: u64,
    pub avg_gpu_pct: f32,
    pub bytes_up: u64,
    pub bytes_down: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskLease {
    pub task_id: String,
    pub job_id: String,
    pub pool_id: String,
    pub node_id: Option<String>,
    pub runner: RunnerKind,
    /// Structured payload slice for this individual chunk (e.g., frame range or segment bounds).
    #[serde(default)]
    pub payload: serde_json::Value,
    /// Optional mid-chunk checkpoint (e.g., last rendered frame, byte offset, or inner step)
    /// so dynamic battery/thermal pauses resume without repeating finished work.
    #[serde(default)]
    pub checkpoint: Option<serde_json::Value>,
    /// Last node that dynamically paused this task so another helper can take over immediately.
    #[serde(default)]
    pub last_paused_node_id: Option<String>,
    pub capability_token: Option<String>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub attempt: u32,
    pub max_attempts: u32,
    pub status: TaskStatus,
    pub output_hashes: Vec<String>,
    pub metrics: TaskMetrics,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErasureConfig {
    pub k: usize,
    pub n: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlobManifest {
    pub root_blake3: String,
    pub total_bytes: u64,
    pub chunk_size: usize,
    pub encrypted: bool,
    pub erasure: Option<ErasureConfig>,
    pub chunk_hashes: Vec<String>,
    pub chunk_holders: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub pool_id: String,
    pub node_id: String,
    pub actor_id: String,
    pub action: String,
    pub job_id: Option<String>,
    pub task_id: Option<String>,
    pub runner: Option<RunnerKind>,
    pub detail: String,
    pub duration_ms: Option<u64>,
    pub bytes_transferred: Option<u64>,
}

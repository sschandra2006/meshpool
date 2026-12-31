use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    JobRequirements, NodeCard, NodeRole, RunnerKind, SplitPolicy, TaskLease, TaskMetrics,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolSummary {
    pub pool_id: String,
    pub name: String,
    pub owner_node_id: String,
    pub created_at: DateTime<Utc>,
    pub lab_admin_paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePoolRequest {
    pub name: String,
    pub owner_node_id: String,
    pub owner_display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInviteRequest {
    pub ttl_minutes: Option<i64>,
    pub default_role: Option<NodeRole>,
    pub max_uses: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolInvite {
    pub code: String,
    pub pool_id: String,
    pub default_role: NodeRole,
    pub expires_at: DateTime<Utc>,
    pub max_uses: u32,
    pub used_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinRequestPayload {
    pub invite_code: String,
    pub node_card: NodeCard,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinRequestRecord {
    pub request_id: String,
    pub pool_id: String,
    pub invite_code: String,
    pub node_id: String,
    pub display_name: String,
    pub zone_id: String,
    pub requested_at: DateTime<Utc>,
    pub status: String,
    pub assigned_role: Option<NodeRole>,
    pub node_card: NodeCard,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApproveJoinRequest {
    pub role: NodeRole,
    pub approver_node_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatRequest {
    pub node_card: NodeCard,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatResponse {
    pub accepted: bool,
    pub pool_paused: bool,
    pub server_time: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitJobRequest {
    pub title: String,
    pub owner_id: String,
    pub pool_id: String,
    pub runner: RunnerKind,
    pub model_id: Option<String>,
    #[serde(default)]
    pub input_hashes: Vec<String>,
    #[serde(default)]
    pub params: serde_json::Value,
    #[serde(default)]
    pub requirements: JobRequirements,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub split_policy: SplitPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobStatusResponse {
    pub job: crate::JobSpec,
    pub tasks: Vec<TaskLease>,
    pub done_count: usize,
    pub running_count: usize,
    pub queued_count: usize,
    pub failed_count: usize,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimTaskRequest {
    pub pool_id: String,
    pub node_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimTaskResponse {
    pub task: Option<TaskLease>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompleteTaskRequest {
    pub node_id: String,
    pub output_hashes: Vec<String>,
    pub metrics: TaskMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailTaskRequest {
    pub node_id: String,
    pub error: String,
    pub retryable: bool,
    /// When true (e.g., low battery, unplugged AC, temp spike, user pause/reject),
    /// the task is requeued WITHOUT consuming a permanent retry attempt so it
    /// always resumes and completes once the device recovers or another helper joins.
    #[serde(default)]
    pub paused_by_guardrail: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolPauseRequest {
    pub paused: bool,
    pub actor_node_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkApproveRequest {
    pub role: NodeRole,
    pub approver_node_id: String,
    #[serde(default)]
    pub request_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskHeartbeatRequest {
    pub node_id: String,
    pub extend_secs: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskCheckpointRequest {
    pub node_id: String,
    pub checkpoint: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserWorkerRegisterRequest {
    pub pool_id: String,
    pub invite_code: Option<String>,
    pub display_name: String,
    pub device_kind: crate::DeviceKind,
    pub zone_id: String,
    pub cpu_cores: u32,
    pub ram_mb: u64,
    pub has_webgpu: bool,
    pub on_ac_power: bool,
    pub battery_pct: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultShardRecord {
    pub object_id: String,
    pub pool_id: String,
    pub owner_node_id: String,
    pub nonce_b64: String,
    pub original_ciphertext_len: usize,
    pub erasure_k: usize,
    pub erasure_n: usize,
    pub shard_hashes: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrefixCacheEntry {
    pub hash: String,
    pub pool_id: String,
    pub label: String,
    pub token_count: u64,
    pub holder_node_id: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTrainingRoundRequest {
    pub pool_id: String,
    pub model_id: String,
    pub initial_weights: Vec<f64>,
    pub expected_workers: usize,
    pub outer_lr: Option<f64>,
    pub momentum: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitPseudoGradientRequest {
    pub node_id: String,
    pub pseudo_gradient: Vec<f64>,
    pub local_steps: u32,
    pub local_loss: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySummary {
    pub pool_id: String,
    pub total_nodes: usize,
    pub online_nodes: usize,
    pub by_device_kind: std::collections::BTreeMap<String, usize>,
    pub by_tier: std::collections::BTreeMap<String, usize>,
    pub estimated_active_watts: f32,
    pub estimated_10h_kwh: f32,
    pub campus_ingress_saved_pct: f32,
    pub tasks_done: usize,
    pub tasks_queued: usize,
    pub tasks_running: usize,
}


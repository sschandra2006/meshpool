use std::process::Stdio;
use std::time::Instant;

use async_trait::async_trait;
use axum::extract::State;
use axum::response::sse::{Event, Sse};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_util::{stream, StreamExt};
use mesh_core::{
    recommend_frontier_model, MeshError, NodeCard, RunnerKind, TaskLease, TaskMetrics,
};
use mesh_guard::find_windows_blender;
use mesh_net::assert_loopback_bind;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub output_hashes: Vec<String>,
    pub metrics: TaskMetrics,
    pub log_tail: String,
}

#[async_trait]
pub trait MeshRunner: Send + Sync {
    fn kind(&self) -> RunnerKind;
    async fn execute(&self, task: &TaskLease, cancel: CancellationToken) -> Result<RunOutcome, MeshError>;
}

/// Safe argument builder for headless Blender frame-chunk rendering (no shell interpolation).
pub fn build_blender_args(task: &TaskLease) -> Result<Vec<String>, MeshError> {
    let blend_file = task
        .payload
        .get("blend_file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| MeshError::InvalidInput("missing blend_file parameter".to_string()))?;
    let start = task
        .payload
        .get("frame_start")
        .and_then(|v| v.as_u64())
        .unwrap_or(1);
    let end = task
        .payload
        .get("frame_end")
        .and_then(|v| v.as_u64())
        .unwrap_or(start);
    let mut args = vec!["-b".to_string(), blend_file.to_string()];
    if let Some(out) = task.payload.get("output_pattern").and_then(|v| v.as_str()) {
        if !out.is_empty() {
            args.push("-o".to_string());
            args.push(out.to_string());
        }
    }
    args.push("-s".to_string());
    args.push(start.to_string());
    args.push("-e".to_string());
    args.push(end.to_string());
    args.push("-a".to_string());
    Ok(args)
}

/// Safe argument builder for FFmpeg segment transcoding (no shell interpolation).
pub fn build_ffmpeg_args(task: &TaskLease) -> Result<Vec<String>, MeshError> {
    let input = task
        .payload
        .get("input_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| MeshError::InvalidInput("missing input_path parameter".to_string()))?;
    let output = task
        .payload
        .get("output_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| MeshError::InvalidInput("missing output_path parameter".to_string()))?;
    let start = task.payload.get("start_secs").and_then(|v| v.as_u64()).unwrap_or(0);
    let dur = task.payload.get("duration_secs").and_then(|v| v.as_u64()).unwrap_or(15);
    let codec = task
        .payload
        .get("codec")
        .and_then(|v| v.as_str())
        .unwrap_or("libx264");

    Ok(vec![
        "-y".to_string(),
        "-ss".to_string(),
        start.to_string(),
        "-t".to_string(),
        dur.to_string(),
        "-i".to_string(),
        input.to_string(),
        "-c:v".to_string(),
        codec.to_string(),
        "-c:a".to_string(),
        "copy".to_string(),
        output.to_string(),
    ])
}

/// Safe argument builder for managed `llama-server` wired to loopback-only RPC bridges.
pub fn build_llama_server_cmd(
    model_path: &str,
    bind_host: &str,
    port: u16,
    ctx_size: u32,
    n_gpu_layers: u32,
    rpc_endpoints: &[String],
    tensor_splits: &[f32],
) -> Result<Vec<String>, MeshError> {
    assert_loopback_bind(bind_host)?;
    for ep in rpc_endpoints {
        let host = ep.split(':').next().unwrap_or("");
        assert_loopback_bind(host)?;
    }
    let mut args = vec![
        "-m".to_string(),
        model_path.to_string(),
        "--host".to_string(),
        bind_host.to_string(),
        "--port".to_string(),
        port.to_string(),
        "-c".to_string(),
        ctx_size.to_string(),
        "-ngl".to_string(),
        n_gpu_layers.to_string(),
    ];
    if !rpc_endpoints.is_empty() {
        args.push("--rpc".to_string());
        args.push(rpc_endpoints.join(","));
    }
    if !tensor_splits.is_empty() {
        let formatted: Vec<String> = tensor_splits.iter().map(|v| format!("{v:.2}")).collect();
        args.push("--tensor-split".to_string());
        args.push(formatted.join(","));
    }
    Ok(args)
}

/// Safe argument builder for managed `llama.cpp` `rpc-server` strictly bound to `127.0.0.1`.
pub fn build_llama_rpc_args(host: &str, port: u16) -> Result<Vec<String>, MeshError> {
    assert_loopback_bind(host)?;
    Ok(vec![
        "--host".to_string(),
        host.to_string(),
        "--port".to_string(),
        port.to_string(),
    ])
}

async fn run_command_cancellable(
    program: &str,
    args: &[String],
    cancel: CancellationToken,
) -> Result<RunOutcome, MeshError> {
    let start = Instant::now();
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| MeshError::RunnerNotAllowed(format!("failed to spawn {program}: {e}")))?;

    tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(MeshError::GuardrailBlocked("task preempted immediately by local guardrail / kill switch".to_string()))
        }
        status = child.wait() => {
            let status = status.map_err(|e| MeshError::Storage(format!("wait {program}: {e}")))?;
            let duration_ms = start.elapsed().as_millis() as u64;
            if status.success() {
                Ok(RunOutcome {
                    output_hashes: Vec::new(),
                    metrics: TaskMetrics {
                        duration_ms,
                        ..Default::default()
                    },
                    log_tail: format!("{program} exited with status {status}"),
                })
            } else {
                Err(MeshError::Storage(format!("{program} failed with status {status}")))
            }
        }
    }
}

pub struct FfmpegRunner;

#[async_trait]
impl MeshRunner for FfmpegRunner {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Ffmpeg
    }

    async fn execute(&self, task: &TaskLease, cancel: CancellationToken) -> Result<RunOutcome, MeshError> {
        if task.payload.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false) {
            return simulate_run(task, cancel, 150).await;
        }
        let args = build_ffmpeg_args(task)?;
        run_command_cancellable("ffmpeg", &args, cancel).await
    }
}

pub struct BlenderRunner;

#[async_trait]
impl MeshRunner for BlenderRunner {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Blender
    }

    async fn execute(&self, task: &TaskLease, cancel: CancellationToken) -> Result<RunOutcome, MeshError> {
        if task.payload.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false) {
            return simulate_run(task, cancel, 180).await;
        }
        let args = build_blender_args(task)?;
        let bin = find_windows_blender()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "blender".to_string());
        run_command_cancellable(&bin, &args, cancel).await
    }
}

pub struct WasmRunner;

#[async_trait]
impl MeshRunner for WasmRunner {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Wasm
    }

    async fn execute(&self, task: &TaskLease, cancel: CancellationToken) -> Result<RunOutcome, MeshError> {
        if task.payload.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false) {
            return simulate_run(task, cancel, 100).await;
        }
        // Safe deterministic in-process compute sandbox (zero shell execution).
        // Supports: tokenize/stats, blake3_hash, dot_product (embeddings/eval scoring).
        let start = Instant::now();
        if cancel.is_cancelled() {
            return Err(MeshError::GuardrailBlocked("task cancelled before start".to_string()));
        }
        let op = task.payload.get("op").and_then(|v| v.as_str()).unwrap_or("tokenize");
        let digest = match op {
            "dot_product" => {
                let a = task.payload.get("a").and_then(|v| v.as_array());
                let b = task.payload.get("b").and_then(|v| v.as_array());
                let score: f64 = match (a, b) {
                    (Some(xs), Some(ys)) => xs
                        .iter()
                        .zip(ys.iter())
                        .filter_map(|(x, y)| Some(x.as_f64()? * y.as_f64()?))
                        .sum(),
                    _ => 0.0,
                };
                blake3::hash(format!("{score:.8}").as_bytes()).to_hex().to_string()
            }
            _ => {
                let text = task.payload.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let normalized: String = text
                    .split_whitespace()
                    .map(|w| w.to_lowercase())
                    .collect::<Vec<_>>()
                    .join(" ");
                blake3::hash(normalized.as_bytes()).to_hex().to_string()
            }
        };
        Ok(RunOutcome {
            output_hashes: vec![digest],
            metrics: TaskMetrics {
                duration_ms: start.elapsed().as_millis() as u64,
                peak_ram_mb: 32,
                avg_gpu_pct: 0.0,
                bytes_up: 64,
                bytes_down: task.payload.to_string().len() as u64,
            },
            log_tail: format!("safe sandbox op '{op}' completed deterministically"),
        })
    }
}

async fn simulate_run(
    task: &TaskLease,
    cancel: CancellationToken,
    millis: u64,
) -> Result<RunOutcome, MeshError> {
    let start = Instant::now();
    tokio::select! {
        _ = cancel.cancelled() => {
            Err(MeshError::GuardrailBlocked("task cancelled by local guardrail".to_string()))
        }
        _ = tokio::time::sleep(std::time::Duration::from_millis(millis)) => {
            Ok(RunOutcome {
                output_hashes: vec![format!("sim-{}", &task.task_id[..8.min(task.task_id.len())])],
                metrics: TaskMetrics {
                    duration_ms: start.elapsed().as_millis() as u64,
                    peak_ram_mb: 128,
                    avg_gpu_pct: 12.0,
                    bytes_up: 1024,
                    bytes_down: 512,
                },
                log_tail: format!("simulated {} chunk completed cleanly", task.runner.as_str()),
            })
        }
    }
}

/// Safe argument builder for optional rootless Docker/Podman container jobs.
/// Applies strict hardening: `--rm --network=none --read-only --security-opt no-new-privileges`.
pub fn build_rootless_docker_args(task: &TaskLease) -> Result<Vec<String>, MeshError> {
    let image = task
        .payload
        .get("image")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .ok_or_else(|| MeshError::InvalidInput("missing valid container image".to_string()))?;
    let mem = task
        .payload
        .get("memory_limit")
        .and_then(|v| v.as_str())
        .unwrap_or("2g");
    let cpus = task
        .payload
        .get("cpu_limit")
        .and_then(|v| v.as_str())
        .unwrap_or("2");
    let mut args = vec![
        "run".to_string(),
        "--rm".to_string(),
        "--network=none".to_string(),
        "--read-only".to_string(),
        "--security-opt".to_string(),
        "no-new-privileges".to_string(),
        "--user".to_string(),
        "1000:1000".to_string(),
        "--memory".to_string(),
        mem.to_string(),
        "--cpus".to_string(),
        cpus.to_string(),
        image.to_string(),
    ];
    if let Some(cmd_arr) = task.payload.get("args").and_then(|v| v.as_array()) {
        for item in cmd_arr {
            if let Some(s) = item.as_str() {
                args.push(s.to_string());
            }
        }
    }
    Ok(args)
}

pub struct DockerRunner;

#[async_trait]
impl MeshRunner for DockerRunner {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Docker
    }

    async fn execute(&self, task: &TaskLease, cancel: CancellationToken) -> Result<RunOutcome, MeshError> {
        if task.payload.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false) {
            return simulate_run(task, cancel, 120).await;
        }
        let args = build_rootless_docker_args(task)?;
        let bin = if command_exists_quick("podman") { "podman" } else { "docker" };
        run_command_cancellable(bin, &args, cancel).await
    }
}

fn command_exists_quick(bin: &str) -> bool {
    std::process::Command::new(if cfg!(windows) { "where" } else { "which" })
        .arg(bin)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Dispatch a task strictly through the allowlisted typed runner registry.
pub async fn dispatch_task(
    task: &TaskLease,
    allow_docker: bool,
    cancel: CancellationToken,
) -> Result<RunOutcome, MeshError> {
    if !task.runner.is_safe_default() && !allow_docker {
        return Err(MeshError::RunnerNotAllowed(format!(
            "runner '{}' is blocked unless host owner enables opt-in",
            task.runner.as_str()
        )));
    }
    match task.runner {
        RunnerKind::Ffmpeg => FfmpegRunner.execute(task, cancel).await,
        RunnerKind::Blender => BlenderRunner.execute(task, cancel).await,
        RunnerKind::Wasm => WasmRunner.execute(task, cancel).await,
        RunnerKind::Vault | RunnerKind::LlmServe | RunnerKind::TrainDiloco | RunnerKind::Sccache => {
            simulate_run(task, cancel, 100).await
        }
        RunnerKind::Docker => DockerRunner.execute(task, cancel).await,
    }
}

/// Shared state for the local OpenAI-compatible `/v1` API served on `http://localhost:8080/v1`.
#[derive(Clone)]
pub struct OpenAiProxyState {
    pub pool_nodes: std::sync::Arc<tokio::sync::RwLock<Vec<NodeCard>>>,
    pub upstream_llama_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChatCompletionRequest {
    pub model: Option<String>,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub stream: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

pub fn openai_v1_router(state: OpenAiProxyState) -> Router {
    Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/chat/completions", post(chat_completions))
        .with_state(state)
}

async fn list_models(State(state): State<OpenAiProxyState>) -> impl IntoResponse {
    let nodes = state.pool_nodes.read().await;
    let rec = recommend_frontier_model(&nodes);
    let now = Utc::now().timestamp();
    let data: Vec<serde_json::Value> = rec
        .all_tiers
        .iter()
        .map(|m| {
            serde_json::json!({
                "id": m.id,
                "object": "model",
                "created": now,
                "owned_by": "meshpool",
                "meta": {
                    "display_name": m.display_name,
                    "active_params": m.active_params,
                    "total_params": m.total_params,
                    "recommended": m.id == rec.recommended.id,
                }
            })
        })
        .collect();
    Json(serde_json::json!({
        "object": "list",
        "data": data,
        "meshpool_recommendation": rec
    }))
}

async fn chat_completions(
    State(state): State<OpenAiProxyState>,
    Json(req): Json<ChatCompletionRequest>,
) -> axum::response::Response {
    let nodes = state.pool_nodes.read().await;
    let rec = recommend_frontier_model(&nodes);
    let model_id = req.model.clone().unwrap_or_else(|| rec.recommended.id.clone());
    let user_prompt = req
        .messages
        .last()
        .map(|m| m.content.as_str())
        .unwrap_or("");

    let reply = if let Some(base) = &state.upstream_llama_url {
        // Security invariant: raw local llama-server endpoint must bind to loopback only
        // (unless HTTPS cloud endpoint is explicitly configured).
        let is_https = base.starts_with("https://");
        let host_part = base
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .split(['/', ':'])
            .next()
            .unwrap_or("");
        if !is_https && assert_loopback_bind(host_part).is_err() {
            return (
                axum::http::StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({
                    "error": format!("Refusing non-loopback plain-HTTP upstream llama-server '{base}'; use 127.0.0.1 over E2EE tunnel or HTTPS.")
                })),
            )
                .into_response();
        }
        let client = reqwest::Client::new();
        let target = format!("{}/v1/chat/completions", base.trim_end_matches('/'));
        let payload = serde_json::json!({
            "model": req.model.clone().unwrap_or_else(|| rec.recommended.id.clone()),
            "messages": req.messages,
            "stream": req.stream
        });
        let mut builder = client.post(&target).json(&payload);
        // Optional hybrid cloud frontier API key (only forwarded over HTTPS when explicitly set).
        if is_https {
            if let Ok(key) = std::env::var("MESHPOOL_CLOUD_API_KEY") {
                if !key.trim().is_empty() {
                    builder = builder.bearer_auth(key.trim());
                }
            }
        }
        if req.stream {
            match builder.send().await {
                Ok(resp) if resp.status().is_success() => {
                    let byte_stream = resp.bytes_stream();
                    let sse_stream = byte_stream.filter_map(|res| async move {
                        let Ok(bytes) = res else { return None };
                        let text = String::from_utf8_lossy(&bytes);
                        let lines: Vec<String> = text
                            .lines()
                            .filter_map(|l| l.strip_prefix("data:").map(|d| d.trim().to_string()))
                            .collect();
                        if lines.is_empty() {
                            None
                        } else {
                            Some(Ok::<_, std::convert::Infallible>(
                                Event::default().data(lines.join("\n")),
                            ))
                        }
                    });
                    return Sse::new(sse_stream).into_response();
                }
                _ => format!(
                    "[MeshPool {}] Upstream llama-server ({base}) unreachable for streaming.",
                    rec.recommended.display_name
                ),
            }
        } else {
            match builder.send().await {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(body) = resp.json::<serde_json::Value>().await {
                        if let Some(content) = body["choices"][0]["message"]["content"].as_str() {
                            content.to_string()
                        } else {
                            return Json(body).into_response();
                        }
                    } else {
                        format!("[MeshPool {}] Invalid JSON from upstream llama-server.", rec.recommended.display_name)
                    }
                }
                _ => format!(
                    "[MeshPool {}] Upstream llama-server ({base}) unreachable; ensure llama-server is bound to 127.0.0.1.",
                    rec.recommended.display_name
                ),
            }
        }
    } else {
        format!(
            "[MeshPool local /v1 online] Pool has {} node(s) ({:.1} GB usable memory). Auto-selected model: {} ({}, {} active). Start llama-server on 127.0.0.1 to generate live weights output. Echo: \"{}\"",
            rec.online_nodes,
            rec.pooled_usable_memory_gb,
            rec.recommended.display_name,
            rec.recommended.quant_label,
            rec.recommended.active_params,
            user_prompt.chars().take(180).collect::<String>()
        )
    };

    let created = Utc::now().timestamp();
    let id = format!("chatcmpl-{}", uuid::Uuid::new_v4());

    if req.stream {
        let tokens: Vec<String> = reply.split_whitespace().map(|w| format!("{w} ")).collect();
        let events = tokens.into_iter().map(move |tok| {
            let chunk = serde_json::json!({
                "id": id,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model_id,
                "choices": [{
                    "index": 0,
                    "delta": { "content": tok },
                    "finish_reason": serde_json::Value::Null
                }]
            });
            Ok::<_, std::convert::Infallible>(Event::default().data(chunk.to_string()))
        });
        let done = stream::once(async {
            Ok::<_, std::convert::Infallible>(Event::default().data("[DONE]"))
        });
        Sse::new(stream::iter(events).chain(done)).into_response()
    } else {
        Json(serde_json::json!({
            "id": id,
            "object": "chat.completion",
            "created": created,
            "model": model_id,
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": reply },
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": user_prompt.split_whitespace().count(),
                "completion_tokens": reply.split_whitespace().count(),
                "total_tokens": user_prompt.split_whitespace().count() + reply.split_whitespace().count()
            }
        }))
        .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llama_rpc_refuses_public_bind() {
        assert!(build_llama_rpc_args("127.0.0.1", 50052).is_ok());
        assert!(build_llama_rpc_args("0.0.0.0", 50052).is_err());
    }

    #[test]
    fn ffmpeg_and_blender_args_are_typed_and_safe() {
        let task = TaskLease {
            task_id: "t1".into(),
            job_id: "j1".into(),
            pool_id: "p1".into(),
            node_id: None,
            runner: RunnerKind::Blender,
            payload: serde_json::json!({"blend_file": "scene.blend", "frame_start": 10, "frame_end": 20}),
            checkpoint: None,
            last_paused_node_id: None,
            capability_token: None,
            lease_expires_at: None,
            attempt: 1,
            max_attempts: 3,
            status: mesh_core::TaskStatus::Running,
            output_hashes: vec![],
            metrics: TaskMetrics::default(),
            last_error: None,
        };
        let b = build_blender_args(&task).unwrap();
        assert_eq!(b, vec!["-b", "scene.blend", "-s", "10", "-e", "20", "-a"]);
    }

    #[tokio::test]
    async fn wasm_safe_sandbox_executes_deterministic_ops() {
        let task = TaskLease {
            task_id: "t-wasm".into(),
            job_id: "j-wasm".into(),
            pool_id: "p1".into(),
            node_id: Some("n1".into()),
            runner: RunnerKind::Wasm,
            payload: serde_json::json!({ "op": "dot_product", "a": [1.0, 2.0, 3.0], "b": [4.0, 5.0, 6.0] }),
            checkpoint: None,
            last_paused_node_id: None,
            capability_token: None,
            lease_expires_at: None,
            attempt: 1,
            max_attempts: 3,
            status: mesh_core::TaskStatus::Running,
            output_hashes: vec![],
            metrics: TaskMetrics::default(),
            last_error: None,
        };
        let out = WasmRunner.execute(&task, CancellationToken::new()).await.unwrap();
        assert_eq!(out.output_hashes.len(), 1);
        assert_eq!(out.output_hashes[0], blake3::hash(b"32.00000000").to_hex().to_string());
    }

    #[tokio::test]
    async fn real_ffmpeg_segment_transcode_if_installed() {
        let has_ffmpeg = std::process::Command::new(if cfg!(windows) { "where" } else { "which" })
            .arg("ffmpeg")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !has_ffmpeg {
            return;
        }
        let dir = std::env::temp_dir().join(format!("meshpool_ff_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("input.mp4");
        let out_seg = dir.join("seg0.mp4");

        let gen = std::process::Command::new("ffmpeg")
            .args([
                "-y", "-f", "lavfi", "-i", "testsrc=duration=2:size=160x120:rate=15",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", src.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(gen.status.success(), "failed to generate synthetic test video");

        let task = TaskLease {
            task_id: "t-ff".into(),
            job_id: "j-ff".into(),
            pool_id: "p1".into(),
            node_id: Some("n1".into()),
            runner: RunnerKind::Ffmpeg,
            payload: serde_json::json!({
                "input_path": src.to_str().unwrap(),
                "output_path": out_seg.to_str().unwrap(),
                "start_secs": 0,
                "duration_secs": 1,
                "codec": "libx264"
            }),
            checkpoint: None,
            last_paused_node_id: None,
            capability_token: None,
            lease_expires_at: None,
            attempt: 1,
            max_attempts: 3,
            status: mesh_core::TaskStatus::Running,
            output_hashes: vec![],
            metrics: TaskMetrics::default(),
            last_error: None,
        };
        let res = FfmpegRunner.execute(&task, CancellationToken::new()).await.unwrap();
        assert!(out_seg.is_file());
        assert!(std::fs::metadata(&out_seg).unwrap().len() > 1024);
        assert!(res.log_tail.contains("exited with status"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn kill_switch_preempts_real_subprocess_under_1s() {
        let engine = mesh_guard::GuardEngine::new(mesh_core::Guardrails::default());
        let cancel = engine.task_cancellation_token();
        let (prog, args): (&str, Vec<String>) = if cfg!(windows) {
            ("powershell", vec!["-NoProfile".into(), "-Command".into(), "Start-Sleep -Seconds 30".into()])
        } else {
            ("sleep", vec!["30".into()])
        };
        let t0 = Instant::now();
        let killer = engine.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            killer.trigger_kill_switch();
        });
        let res = run_command_cancellable(prog, &args, cancel).await;
        let elapsed_ms = t0.elapsed().as_millis();
        assert!(res.is_err());
        assert!(elapsed_ms < 1000, "preemption took {elapsed_ms}ms (must be <1000ms)");
    }

    #[tokio::test]
    async fn openai_proxy_forwards_loopback_and_blocks_insecure_remote() {
        // 1. Mock loopback llama-server
        let mock = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                Json(serde_json::json!({
                    "choices": [{ "message": { "role": "assistant", "content": "live-from-llama" } }]
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = listener.local_addr().unwrap();
        tokio::spawn(async move { let _ = axum::serve(listener, mock).await; });

        // 2. Proxy pointing to loopback works
        let proxy = openai_v1_router(OpenAiProxyState {
            pool_nodes: std::sync::Arc::new(tokio::sync::RwLock::new(vec![])),
            upstream_llama_url: Some(format!("http://{mock_addr}")),
        });
        let pl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = pl.local_addr().unwrap();
        tokio::spawn(async move { let _ = axum::serve(pl, proxy).await; });

        let client = reqwest::Client::new();
        let resp: serde_json::Value = client
            .post(format!("http://{proxy_addr}/v1/chat/completions"))
            .json(&serde_json::json!({ "messages": [{"role": "user", "content": "hi"}], "stream": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["choices"][0]["message"]["content"], "live-from-llama");

        // 3. Insecure non-loopback plain-HTTP upstream is rejected (502)
        let bad_proxy = openai_v1_router(OpenAiProxyState {
            pool_nodes: std::sync::Arc::new(tokio::sync::RwLock::new(vec![])),
            upstream_llama_url: Some("http://192.168.1.99:8080".to_string()),
        });
        let bpl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bad_addr = bpl.local_addr().unwrap();
        tokio::spawn(async move { let _ = axum::serve(bpl, bad_proxy).await; });

        let status = client
            .post(format!("http://{bad_addr}/v1/chat/completions"))
            .json(&serde_json::json!({ "messages": [{"role": "user", "content": "hi"}], "stream": false }))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 502);
    }

    #[tokio::test]
    async fn rootless_docker_runner_hardens_args_and_respects_opt_in() {
        let task = TaskLease {
            task_id: "t-doc".into(),
            job_id: "j-doc".into(),
            pool_id: "p1".into(),
            node_id: Some("n1".into()),
            runner: RunnerKind::Docker,
            payload: serde_json::json!({ "image": "alpine:3.20", "args": ["echo", "ok"], "dry_run": true }),
            checkpoint: None,
            last_paused_node_id: None,
            capability_token: None,
            lease_expires_at: None,
            attempt: 1,
            max_attempts: 3,
            status: mesh_core::TaskStatus::Running,
            output_hashes: vec![],
            metrics: TaskMetrics::default(),
            last_error: None,
        };
        // Blocked by default
        assert!(dispatch_task(&task, false, CancellationToken::new()).await.is_err());
        // Hardened args when opted in
        let args = build_rootless_docker_args(&task).unwrap();
        assert!(args.contains(&"--network=none".to_string()));
        assert!(args.contains(&"--read-only".to_string()));
        assert!(args.contains(&"no-new-privileges".to_string()));
        // Dry-run succeeds when owner opts in
        assert!(dispatch_task(&task, true, CancellationToken::new()).await.is_ok());
    }

    #[tokio::test]
    async fn openai_proxy_streams_live_sse_from_loopback_upstream() {
        let mock = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                let chunks = vec![
                    Ok::<_, std::convert::Infallible>(Event::default().data("{\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}")),
                    Ok::<_, std::convert::Infallible>(Event::default().data("{\"choices\":[{\"delta\":{\"content\":\"SSE!\"}}]}")),
                    Ok::<_, std::convert::Infallible>(Event::default().data("[DONE]")),
                ];
                Sse::new(stream::iter(chunks))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = listener.local_addr().unwrap();
        tokio::spawn(async move { let _ = axum::serve(listener, mock).await; });

        let proxy = openai_v1_router(OpenAiProxyState {
            pool_nodes: std::sync::Arc::new(tokio::sync::RwLock::new(vec![])),
            upstream_llama_url: Some(format!("http://{mock_addr}")),
        });
        let pl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = pl.local_addr().unwrap();
        tokio::spawn(async move { let _ = axum::serve(pl, proxy).await; });

        let body = reqwest::Client::new()
            .post(format!("http://{proxy_addr}/v1/chat/completions"))
            .json(&serde_json::json!({ "messages": [{"role": "user", "content": "hi"}], "stream": true }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(body.contains("Hello "));
        assert!(body.contains("SSE!"));
        assert!(body.contains("[DONE]"));
    }

    #[test]
    fn llama_supervisor_builds_loopback_rpc_cmd_and_rejects_public_rpc() {
        let ok = build_llama_server_cmd(
            "Qwen4-35B-A3B.gguf",
            "127.0.0.1",
            8081,
            8192,
            99,
            &["127.0.0.1:50052".into(), "127.0.0.1:50053".into()],
            &[0.4, 0.6],
        )
        .unwrap();
        assert!(ok.contains(&"--rpc".to_string()));
        assert!(ok.contains(&"0.40,0.60".to_string()));

        // Must refuse raw non-loopback RPC endpoint
        assert!(build_llama_server_cmd(
            "model.gguf",
            "127.0.0.1",
            8081,
            4096,
            99,
            &["192.168.1.44:50052".into()],
            &[],
        )
        .is_err());
    }
}

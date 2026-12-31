use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use chrono::{Local, Timelike, Utc};
use mesh_core::{AuditEvent, GpuBackend, Guardrails, HardwareCaps, MeshError, RunnerKind};
use serde::{Deserialize, Serialize};
use sysinfo::System;
use tokio_util::sync::CancellationToken;

/// Live host telemetry snapshot evaluated before/during every task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostTelemetry {
    pub on_ac_power: bool,
    pub battery_pct: u8,
    pub idle_secs: u32,
    pub cpu_pct: f32,
    pub gpu_pct: f32,
    pub temp_c: f32,
    pub ram_free_mb: u64,
}

impl Default for HostTelemetry {
    fn default() -> Self {
        Self {
            on_ac_power: true,
            battery_pct: 100,
            idle_secs: 600,
            cpu_pct: 10.0,
            gpu_pct: 5.0,
            temp_c: 45.0,
            ram_free_mb: 4096,
        }
    }
}

/// Read real live battery & AC power status from the host OS (`<1ms`, zero subprocess).
#[cfg(windows)]
pub fn probe_power_status() -> (bool, u8) {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    extern "system" {
        fn GetSystemPowerStatus(lp_status: *mut SystemPowerStatus) -> i32;
    }
    let mut s = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 0,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: 0,
        battery_full_life_time: 0,
    };
    let ok = unsafe { GetSystemPowerStatus(&mut s) };
    if ok == 0 {
        return (true, 100);
    }
    let on_ac = s.ac_line_status != 0; // 1 = AC online, 255 = unknown/desktop
    let pct = if s.battery_life_percent <= 100 {
        s.battery_life_percent
    } else {
        100
    };
    (on_ac, pct)
}

#[cfg(not(windows))]
pub fn probe_power_status() -> (bool, u8) {
    (true, 100)
}

/// Read real seconds since last mouse/keyboard input on Windows (`GetLastInputInfo`, zero subprocess).
#[cfg(windows)]
pub fn probe_idle_secs() -> u32 {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    extern "system" {
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
        fn GetTickCount() -> u32;
    }
    let mut info = LastInputInfo { cb_size: 8, dw_time: 0 };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return 600;
    }
    let now = unsafe { GetTickCount() };
    now.wrapping_sub(info.dw_time) / 1000
}

#[cfg(not(windows))]
pub fn probe_idle_secs() -> u32 {
    600
}

/// Read real NVIDIA GPU temperature (°C) and utilization (%) via `nvidia-smi` when available.
pub fn probe_gpu_metrics() -> Option<(f32, f32)> {
    let out = Command::new("nvidia-smi")
        .args(["--query-gpu=temperature.gpu,utilization.gpu", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?;
    let (temp_s, util_s) = line.split_once(',')?;
    let temp = temp_s.trim().parse::<f32>().ok()?;
    let util = util_s.trim().parse::<f32>().ok()?;
    Some((temp, util))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardDecision {
    pub allowed: bool,
    pub reason: String,
}

impl GuardDecision {
    pub fn allow() -> Self {
        Self {
            allowed: true,
            reason: "ok".to_string(),
        }
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self {
            allowed: false,
            reason: reason.into(),
        }
    }
}

/// Checks whether `hour:minute` falls inside a window like `"21:00-07:00"` or `"09:00-17:00"`.
pub fn is_within_schedule_window(window: &str, hour: u32, minute: u32) -> bool {
    let trimmed = window.trim();
    if trimmed.is_empty() {
        return true;
    }
    let Some((start_s, end_s)) = trimmed.split_once('-') else {
        return true;
    };
    let parse_hm = |s: &str| -> Option<u32> {
        let (h, m) = s.trim().split_once(':')?;
        let h: u32 = h.parse().ok()?;
        let m: u32 = m.parse().ok()?;
        if h < 24 && m < 60 {
            Some(h * 60 + m)
        } else {
            None
        }
    };
    let (Some(start), Some(end)) = (parse_hm(start_s), parse_hm(end_s)) else {
        return true;
    };
    let now = hour * 60 + minute;
    if start <= end {
        now >= start && now < end
    } else {
        // Overnight window (e.g., 21:00-07:00)
        now >= start || now < end
    }
}

/// Owner-Always-Wins Guardrail Engine with instant `<1s` preemption cancellation token.
#[derive(Clone)]
pub struct GuardEngine {
    guardrails: Arc<RwLock<Guardrails>>,
    active_cancel: Arc<RwLock<CancellationToken>>,
}

impl GuardEngine {
    pub fn new(guardrails: Guardrails) -> Self {
        Self {
            guardrails: Arc::new(RwLock::new(guardrails)),
            active_cancel: Arc::new(RwLock::new(CancellationToken::new())),
        }
    }

    pub fn guardrails(&self) -> Guardrails {
        self.guardrails.read().unwrap().clone()
    }

    pub fn update_guardrails(&self, next: Guardrails) {
        let should_kill = next.snoozed;
        *self.guardrails.write().unwrap() = next;
        if should_kill {
            self.trigger_kill_switch();
        }
    }

    /// Trigger instant snooze / global kill switch. Cancels all running local runner processes immediately.
    pub fn trigger_kill_switch(&self) {
        {
            let mut g = self.guardrails.write().unwrap();
            g.snoozed = true;
        }
        let mut token = self.active_cancel.write().unwrap();
        token.cancel();
        *token = CancellationToken::new();
    }

    /// Resume after snooze.
    pub fn resume(&self) {
        let mut g = self.guardrails.write().unwrap();
        g.snoozed = false;
    }

    /// Obtain a child cancellation token bound to the current active epoch.
    pub fn task_cancellation_token(&self) -> CancellationToken {
        self.active_cancel.read().unwrap().child_token()
    }

    /// Evaluate all local guardrails against live telemetry and runner allowlist.
    pub fn evaluate(&self, telemetry: &HostTelemetry, runner: Option<RunnerKind>) -> GuardDecision {
        let now = Local::now();
        self.evaluate_at(telemetry, runner, now.hour(), now.minute())
    }

    pub fn evaluate_at(
        &self,
        telemetry: &HostTelemetry,
        runner: Option<RunnerKind>,
        local_hour: u32,
        local_minute: u32,
    ) -> GuardDecision {
        let g = self.guardrails.read().unwrap();
        if g.snoozed {
            return GuardDecision::deny("node is snoozed / kill switch active");
        }
        if let Some(r) = runner {
            if !r.is_safe_default() && !g.allow_docker {
                return GuardDecision::deny(format!(
                    "runner '{}' requires explicit local owner opt-in",
                    r.as_str()
                ));
            }
        }
        if g.ac_only && !telemetry.on_ac_power {
            return GuardDecision::deny("AC power required by local guardrail");
        }
        if telemetry.battery_pct < g.min_battery_pct {
            return GuardDecision::deny(format!(
                "battery {}% below floor {}%",
                telemetry.battery_pct, g.min_battery_pct
            ));
        }
        if g.idle_only && telemetry.idle_secs < g.idle_threshold_secs {
            return GuardDecision::deny(format!(
                "host not idle ({}s < {}s)",
                telemetry.idle_secs, g.idle_threshold_secs
            ));
        }
        if telemetry.temp_c > g.max_temp_c as f32 {
            return GuardDecision::deny(format!(
                "temperature {:.1}°C exceeds cap {}°C",
                telemetry.temp_c, g.max_temp_c
            ));
        }
        if telemetry.cpu_pct > g.max_cpu_pct as f32 {
            return GuardDecision::deny(format!(
                "CPU {:.1}% exceeds cap {}%",
                telemetry.cpu_pct, g.max_cpu_pct
            ));
        }
        if telemetry.gpu_pct > g.max_gpu_pct as f32 {
            return GuardDecision::deny(format!(
                "GPU {:.1}% exceeds cap {}%",
                telemetry.gpu_pct, g.max_gpu_pct
            ));
        }
        if let Some(window) = &g.schedule_window {
            if !is_within_schedule_window(window, local_hour, local_minute) {
                return GuardDecision::deny(format!(
                    "outside approved schedule window ({window})"
                ));
            }
        }
        GuardDecision::allow()
    }
}

/// Silent hardware profiler targeting `<10s` startup completion.
pub fn profile_hardware(ssd_quota_mb: u64, allow_docker: bool) -> (HardwareCaps, u64) {
    let start = Instant::now();
    let mut sys = System::new_all();
    sys.refresh_all();

    let cpu_cores = sys.cpus().len().max(1) as u32;
    let ram_total_mb = sys.total_memory() / (1024 * 1024);
    let ram_free_mb = sys.available_memory() / (1024 * 1024);
    let arch = std::env::consts::ARCH.to_string();
    let os = format!(
        "{} {}",
        std::env::consts::OS,
        System::os_version().unwrap_or_default()
    )
    .trim()
    .to_string();

    let (gpu_vendor, gpu_name, vram_free_mb, backend) = detect_gpu();
    let mut encoders = Vec::new();
    let mut runners = vec![RunnerKind::Vault, RunnerKind::Wasm];

    if command_exists("ffmpeg") {
        runners.push(RunnerKind::Ffmpeg);
        match backend {
            GpuBackend::Cuda => encoders.push("h264_nvenc".to_string()),
            GpuBackend::Metal => encoders.push("h264_videotoolbox".to_string()),
            _ => encoders.push("libx264".to_string()),
        }
    }
    if command_exists("blender") || find_windows_blender().is_some() {
        runners.push(RunnerKind::Blender);
    }
    if command_exists("llama-server") || vram_free_mb >= 3_500 || ram_total_mb >= 8_000 {
        runners.push(RunnerKind::LlmServe);
    }
    if allow_docker && command_exists("docker") {
        runners.push(RunnerKind::Docker);
    }

    let ram_bandwidth_gbps = match backend {
        GpuBackend::Metal => 150.0,
        GpuBackend::Cuda => 64.0,
        GpuBackend::Vulkan => 45.0,
        GpuBackend::Cpu => 32.0,
    };

    let caps = HardwareCaps {
        cpu_cores,
        arch,
        os,
        ram_total_mb,
        ram_free_mb,
        ssd_quota_mb,
        gpu_vendor,
        gpu_name,
        vram_free_mb,
        backend,
        encoders,
        runners,
        ram_bandwidth_gbps,
    };
    (caps, start.elapsed().as_millis() as u64)
}

fn command_exists(bin: &str) -> bool {
    let checker = if cfg!(windows) { "where" } else { "which" };
    Command::new(checker)
        .arg(bin)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn find_windows_blender() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let root = Path::new(r"C:\Program Files\Blender Foundation");
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let candidate = entry.path().join("blender.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn detect_gpu() -> (String, String, u64, GpuBackend) {
    // Prefer nvidia-smi when available (fast, exact free VRAM).
    if let Ok(out) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(first) = text.lines().next() {
                if let Some((name, vram_s)) = first.rsplit_once(',') {
                    if let Ok(free_mb) = vram_s.trim().parse::<u64>() {
                        return (
                            "NVIDIA".to_string(),
                            name.trim().to_string(),
                            free_mb,
                            GpuBackend::Cuda,
                        );
                    }
                }
            }
        }
    }

    if cfg!(target_os = "macos") && std::env::consts::ARCH == "aarch64" {
        return (
            "Apple".to_string(),
            "Apple Silicon".to_string(),
            8192,
            GpuBackend::Metal,
        );
    }

    ("CPU".to_string(), "Integrated / CPU".to_string(), 0, GpuBackend::Cpu)
}

/// Append-only local JSONL audit log for Lab Admin Mode transparency.
#[derive(Clone)]
pub struct AuditLog {
    path: PathBuf,
}

impl AuditLog {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, MeshError> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| MeshError::Storage(format!("create audit dir: {e}")))?;
        }
        Ok(Self { path })
    }

    pub fn record(
        &self,
        pool_id: &str,
        node_id: &str,
        actor_id: &str,
        action: &str,
        detail: impl Into<String>,
        job_id: Option<String>,
        task_id: Option<String>,
        runner: Option<RunnerKind>,
        duration_ms: Option<u64>,
        bytes_transferred: Option<u64>,
    ) -> Result<AuditEvent, MeshError> {
        let event = AuditEvent {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            pool_id: pool_id.to_string(),
            node_id: node_id.to_string(),
            actor_id: actor_id.to_string(),
            action: action.to_string(),
            job_id,
            task_id,
            runner,
            detail: detail.into(),
            duration_ms,
            bytes_transferred,
        };
        let line = serde_json::to_string(&event)
            .map_err(|e| MeshError::Storage(format!("serialize audit event: {e}")))?;
        let mut fh = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| MeshError::Storage(format!("open audit log: {e}")))?;
        writeln!(fh, "{line}")
            .map_err(|e| MeshError::Storage(format!("write audit log: {e}")))?;
        Ok(event)
    }

    pub fn recent(&self, limit: usize) -> Vec<AuditEvent> {
        let Ok(fh) = fs::File::open(&self.path) else {
            return Vec::new();
        };
        let reader = BufReader::new(fh);
        let mut events: Vec<AuditEvent> = reader
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<AuditEvent>(&l).ok())
            .collect();
        if events.len() > limit {
            events = events.split_off(events.len() - limit);
        }
        events.reverse();
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overnight_schedule_window_works() {
        assert!(is_within_schedule_window("21:00-07:00", 22, 30));
        assert!(is_within_schedule_window("21:00-07:00", 3, 15));
        assert!(!is_within_schedule_window("21:00-07:00", 12, 0));
        assert!(!is_within_schedule_window("21:00-07:00", 20, 59));
    }

    #[test]
    fn kill_switch_cancels_and_blocks() {
        let engine = GuardEngine::new(Guardrails::default());
        let token = engine.task_cancellation_token();
        assert!(!token.is_cancelled());
        assert!(engine.evaluate(&HostTelemetry::default(), Some(RunnerKind::Ffmpeg)).allowed);

        engine.trigger_kill_switch();
        assert!(token.is_cancelled());
        let decision = engine.evaluate(&HostTelemetry::default(), Some(RunnerKind::Ffmpeg));
        assert!(!decision.allowed);
        assert!(decision.reason.contains("kill switch"));

        engine.resume();
        assert!(engine.evaluate(&HostTelemetry::default(), Some(RunnerKind::Ffmpeg)).allowed);
    }

    #[test]
    fn docker_blocked_without_opt_in() {
        let engine = GuardEngine::new(Guardrails::default());
        let decision = engine.evaluate(&HostTelemetry::default(), Some(RunnerKind::Docker));
        assert!(!decision.allowed);
    }
}

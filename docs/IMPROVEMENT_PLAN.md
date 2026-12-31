# MeshPool — Improvement Plan (From User Scenarios & NexusOS Integration)

> **Saved:** January 1, 2027  
> **Location:** `F:\Meshpool\docs\IMPROVEMENT_PLAN.md`  
> **Purpose:** Focused engineering upgrades to make MeshPool rock-solid for every real-world scenario requested: **any-role pairing by code, dynamic battery/interrupt resilience, real distributed frontier LLMs, overnight personal/NexusOS training, universal devices (phones/tablets/PCs), and one-click app polish.**

---

## Priority 1 — Production Persistence & Zero-Loss Dynamic Resilience

*Addresses: "battery low stops and continues, ultimately completes the task" + "combine coordinator with owner"*

| Upgrade | Why It Matters Right Now | Exact Target Files |
| :--- | :--- | :--- |
| **Persist `training_rounds`, `blobs`, and `sccache` to SQLite + disk** | Currently stored in `AppState` in-memory `HashMap`s — restarting the Owner PC clears cached blobs and active DiLoCo rounds! | `crates/mesh-coordinator/src/lib.rs`, `crates/mesh-blob/src/lib.rs` |
| **Sub-chunk checkpointing (byte-range / step offset)** | Today tasks pause cleanly and requeue at the *chunk* boundary without losing a retry attempt (`paused_by_guardrail: true`). Adding checkpoint metadata inside `TaskLease.payload` lets long Blender/FFmpeg/training tasks resume mid-chunk! | `crates/mesh-core/src/types.rs`, `crates/mesh-runners/src/lib.rs` |
| **Real OS idle + GPU temperature probing** | Windows AC/battery (`GetSystemPowerStatus`) is live today; add Windows `GetLastInputInfo` for true idle-only detection and periodic `nvidia-smi` temp polling in the `250 ms` watcher! | `crates/mesh-guard/src/lib.rs` |
| **Automatic Helper Handover on Long Pause** | If Helper A pauses on low battery for `> 60s`, coordinator automatically prioritizes offering the paused task to Helper B (while keeping progress intact). | `crates/mesh-coordinator/src/lib.rs` |
| **Signed Owner Auth Tokens on Coordinator Mutating Routes** | Currently `approve`, `reject`, `revoke`, `pause`, and `bulk-approve` trust the caller on localhost/LAN. Add Ed25519 owner-session bearer tokens before exposing coordinator over public HTTPS/WAN! | `crates/mesh-coordinator/src/lib.rs`, `crates/mesh-core/src/crypto.rs` |

---

## Priority 2 — True Turnkey Distributed Frontier LLM Engine

*Addresses: "where do open-source models run, how are they dispersed, competing with frontier models with zero token fees"*

| Upgrade | What It Delivers | Exact Target Files |
| :--- | :--- | :--- |
| **Managed `llama.cpp` Supervisor (`rpc-server` + `llama-server`)** | One click in the Owner panel downloads/verifies `llama.cpp`, starts `rpc-server` bound to `127.0.0.1` on helpers, bridges them through the E2EE `seal_stream_frame` tunnel, and auto-launches `llama-server` with exact `--rpc` and layer-split flags from `plan_llm_layers()`. | `crates/mesh-runners/src/lib.rs`, `crates/mesh-agent/src/main.rs` |
| **Auto BLAKE3 Model Weight Seeder (Download Once per Zone)** | Owner enters model ID (e.g., `Qwen4-35B-A3B-Q4_K_M`) → zone leader fetches once → splits into 4 MiB BLAKE3 chunks → sibling lab PCs pull strictly over 1 Gbps LAN via `SignedLanBeacon` discovery! | `crates/mesh-blob/src/lib.rs`, `crates/mesh-net/src/lib.rs` |
| **Zero-Downtime Node-Drop Failover** | When a helper laptop closes its lid mid-LLM chat, coordinator automatically triggers a fresh `plan_llm_layers()` excluding the dropped node and restarts/redirects onto surviving VRAM or standby `Qwen Local 8B` fallback. | `crates/mesh-scheduler/src/lib.rs`, `crates/mesh-coordinator/src/lib.rs` |
| **Field Calibration from Phase 0 Benchmark** | Replace hard-coded `ram_bandwidth_gbps` defaults with live measured RTT + Mbps from `scripts/phase0-bench/bench_network.py`. | `crates/mesh-guard/src/lib.rs`, `crates/mesh-scheduler/src/lib.rs` |

---

## Priority 3 — NexusOS Personal Assistant & MCP Integration

*Addresses: "small personal model for Nexus, voice, MCP for any account/app, running tasks while I step away"*

| Upgrade | What It Delivers | Exact Target Files |
| :--- | :--- | :--- |
| **Ship `meshpool-mcp` Server** | Expose MeshPool tools over MCP (`meshpool_status`, `meshpool_chat`, `meshpool_submit_job`, `meshpool_pause_resume`, `meshpool_pair_code`, `meshpool_training_status`) so **NexusOS** can delegate heavy coding/AI/render jobs directly! | New `crates/mesh-mcp/` or MCP adapter |
| **Live QLoRA + DiLoCo Worker (`scripts/train-nexus-lora/`)** | Ready-to-run Python PyTorch + PEFT + `bitsandbytes` script tuned for **RTX 3050 (4 GB VRAM)**: supports single-laptop `1.5B`/`3B` QLoRA **and** multi-laptop DiLoCo outer-sync directly into `POST /api/training/rounds/:id/pseudo-gradient`! | New `scripts/train-nexus-lora/` |
| **Training Round Control UI** | Add **Start Round**, **Worker Progress**, **Loss Curve**, and **Export GGUF** controls right inside the **Training** tab and Unified Owner Panel. | `apps/desktop/src/App.tsx` |
| **Phone Away-Mode Notifications** | Push lightweight job-complete / approval-needed / low-battery-pause alerts from Coordinator → Nexus `apps/mobile` PWA or webhook. | `crates/mesh-coordinator/src/lib.rs` |

---

## Priority 4 — Universal Devices & Pairing Polish (Brother-Driver UX)

*Addresses: "connect as many devices as possible — laptops, phones, PCs — next, next, install"*

| Upgrade | What It Delivers | Exact Target Files |
| :--- | :--- | :--- |
| **QR Code Pairing Inside Owner Card** | Display a scannable QR code next to `MESH-XXXX-YYYY` so phones/tablets open `/worker.html?coord=...&pool=...&code=...` pre-filled and join in **1 tap**! | `apps/desktop/src/App.tsx`, `apps/desktop/public/worker.html` |
| **Real WebSocket Push (Replace 3s Polling)** | Push node joins, accept/reject updates, battery pauses, and job completion in `<50 ms` over WebSocket — cuts coordinator load dramatically at **200–1,000+ nodes**! | `crates/mesh-coordinator/src/lib.rs`, `apps/desktop/src/App.tsx` |
| **Auto LAN Discovery (Zero URL Typing)** | Broadcast/listen using our already-built `SignedLanBeacon` over UDP multicast on home/lab Wi-Fi so friend PCs auto-detect the Owner's Coordinator URL without typing an IP! | `crates/mesh-net/src/lib.rs`, `crates/mesh-agent/src/main.rs` |
| **Native Auto-Updater + Code Signing** | Code-sign `MeshPool-Setup.exe` (eliminates Windows SmartScreen prompt on friends' laptops) and bundle macOS `.dmg` + Linux `.AppImage` via CI + Tauri 2. | `installer/`, `apps/desktop/src-tauri/` |
| **Dedicated `MeshPool` Icon & Desktop Shortcut Polish** | Add custom vector/ICO app icon to `MeshPool-Setup.exe`, `MeshPool-Launcher.exe`, System Tray, and Desktop shortcut. | `installer/build-installer.ps1`, `installer/Launcher.cs` |

---

## Priority 5 — Safety, Testing & Scale Verification Targets

| Target | Acceptance Metric |
| :--- | :--- |
| **Real 3-Laptop Soak Test** | `Qwen4-35B-A3B` live chat + Blender render + lid-close recovery + low-battery pause/resume across 3 physical laptops |
| **1,000-Node Coordinator Load Test** | Extend `integration_200_nodes.rs` to 1,000 simulated nodes with WebSocket push & SQLite WAL tuning (`p95 heartbeat < 50 ms`) |
| **Zero-Secret Audit Test** | Automated check ensuring no API keys/passwords ever enter `audit.jsonl`, `training_rounds`, or coordinator logs |
| **Installer Upgrade Test** | Verify installing v0.2.0 over v0.1.0 preserves `identity.key`, `config.json`, and local BLAKE3 weight cache |
| **Real `Wasmtime` Embedding** | Upgrade `WasmRunner` to run actual sandboxed `.wasm` modules with CPU fuel & RAM limits alongside built-in safe ops |

---

## Recommended Implementation Order
1. **Quick Wins (1 Weekend):** Persistent SQLite `blobs`/`training_rounds`, real Windows `GetLastInputInfo` idle + `nvidia-smi` temp polling, QR code pairing, and owner auth tokens on coordinator.
2. **Personal AI Milestone (Next 1–2 Weeks):** `scripts/train-nexus-lora/` (RTX 3050 4 GB QLoRA + DiLoCo) + `mesh-mcp` server connecting **NexusOS ↔ MeshPool**.
3. **Turnkey Pooled Frontier AI (Following 2–3 Weeks):** Managed `llama.cpp` supervisor + E2EE `rpc-server` loopback bridge + `SignedLanBeacon` LAN auto-discovery + BLAKE3 weight seeder.
4. **Polish & Scale:** WebSocket live push, custom app icon, Tauri 2 cross-OS installers, code signing, and 1,000-node load test.

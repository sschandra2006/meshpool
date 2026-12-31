# MeshPool — Final Implementation Plan

> **Saved:** January 1, 2027  
> **Location:** `F:\Meshpool\IMPLEMENTATION_PLAN.md`  
> **Mission:** One ultra-simple cross-platform desktop app that lets you approve join requests from **3 friends' laptops → 200+ college lab PCs**, run **frontier-class local open-weight AI models** (rivaling Claude & ChatGPT) as well as **3D rendering, video transcoding, batch compute, LoRA fine-tuning, and encrypted SSD/weight caching**—from anywhere, at any time, even on weak/older PCs.

> **Campus Policy Requirement:** Only install MeshPool on college/university lab PCs with **explicit written permission from the lab administrator or IT department**. MeshPool ships with a built-in **Lab Admin Mode** (off-hours scheduling, idle-only execution, power/thermal/bandwidth caps, zero inbound ports, full audit logs, one-click global kill switch) designed so admins can approve and govern it safely.

---

## 1. The Honest Frontier-Model Strategy (How to Match Claude / ChatGPT Locally)

Instead of chasing a single 2.8T model (`Kimi K3`, which needs 610 GB–1.6 TB and crawls on consumer hardware), MeshPool **automatically picks the strongest frontier-tier open-weight model that fits your currently online pool**:

| Online Pool Size | Pooled Usable Memory (VRAM + RAM) | Best Frontier Open-Weight Target (2026–2027) | Active / Total Params | Quant Footprint (Approx.) | Expected Feel & Speed |
| :--- | :---: | :--- | :---: | :---: | :--- |
| **3 Friends' Laptops** *(e.g., 3 × 8 GB GPU)* | **~24–48 GB** | **`Qwen4-35B-A3B`** *(Apache 2.0, multimodal)* | **3B active** / 35B total | `Q4_K_M`: **~24–25 GB** | Very fast interactive coding & chat; only 3B active weights read per token! |
| **Small Pool / Mini Lab** *(10–15 × 16 GB PCs)* | **~110–180 GB** | **`GLM-5.3-Flash`** *(multimodal, hybrid linear attn, strong agentic coding)* | **18B active** / 320B total | Dynamic 1–3-bit GGUF: **~100–128 GB+** | Frontier-class coding & multi-step reasoning; great LAN speed. |
| **Medium Lab** *(20–30 × 16 GB PCs, 1 Gbps LAN)* | **~240–350 GB+** | **`Kimi K2 / K2.5`** *(1T)* **or** **`DeepSeek-V4.1 Flash`** *(MIT, asymmetric MoE)* | **32B active** / 1T (`K2.5`)<br>**8B prefill / 16B decode** / 552B (`V4.1 Flash`) | `K2.5 UD-TQ1_0`: **~230–247 GB**<br>`V4.1 Flash`: **~300 GB+** | Strong Claude/ChatGPT-tier logic, math, and coding locally across a lab LAN. |
| **Large Lab** *(50–100+ PCs, LAN)* | **~610 GB–1.6 TB** | **`Kimi K3 / K3.1 Pro`** *(2.8T/104B)*, **`GLM-5.3`**, **`DeepSeek-V4 Pro`** | 40B–104B active / 740B–2.8T | `K3 UD-IQ1_S`: **594 GB** (`610 GB` min)<br>`K3 Native`: **1.56 TB** | Research demo (~0.3–1.5 tok/s over serial LAN hops; fragile). |
| **Optional Hybrid Fallback** | Any | **Cloud Frontier API** *(optional user-supplied key)* | — | — | Only triggered when user explicitly asks for 2.8T speed/1M context while keeping docs/RAG private inside MeshPool. |

**Why this ladder works:** Sparse Mixture-of-Experts (MoE) models like `Qwen4-35B-A3B` (**3B active**), `GLM-5.3-Flash` (**18B active**), and `DeepSeek-V4.1 Flash` (**8B/16B active**) give you **frontier reasoning quality** while keeping per-token memory bandwidth tiny enough for pooled laptops and lab PCs!

---

## 2. One-App Experience (Zero Technical Setup)

1. **One Installer** (`MeshPool`, ~15–25 MB) for Windows (`.msi`), macOS (`.dmg`), and Linux (`.AppImage` / `.deb`).
2. **Create or Join a Pool:**
   - Owner clicks **Create Pool** → gets a short invite link/code.
   - Any friend or lab PC clicks **Join Pool** → owner clicks **Approve** (`Friend` / `Contributor` / `Lab Node` role).
3. **Silent 10-Second Hardware Profiler:** Auto-detects CPU cores/arch, RAM free, SSD quota, GPU vendor/VRAM (`CUDA` / `Metal` / `Vulkan` / `iGPU` / `None`), hardware encoders (`NVENC` / `VideoToolbox` / `AMF` / `QSV`), LAN zone, RTT, upload/download Mbps, and AC/battery status.
4. **One Local Endpoint & Dashboard:**
   - Local OpenAI-compatible API at `http://localhost:8080/v1` (plugs directly into **Cursor, VS Code Continue, Open WebUI, CLIs, and apps**).
   - Dashboard tabs: **Chat / Frontier Model**, **Render & Video**, **Batch / Scripts**, **Training**, **Shared Vault / Cache**, **Nodes & Admin**.

---

## 3. Core System Architecture

**Pattern:** Tiny centralized **Control Plane** (auth, join approvals, node directory, queue, stateless relay) + **Zone-Aware Encrypted P2P Data Plane** (`LAN` first, `WAN` direct QUIC second, `Port-443 WSS` relay fallback third).

```mermaid
flowchart TD
    Client["Your Laptop (Anywhere)\nMeshPool UI / CLI / localhost:8080/v1"]
    Ctrl["Coordinator Server\n(Rust axum + SQLite + Relay)\nHandles 1,000+ nodes on 1 vCPU"]

    subgraph Friends["WAN Friends (Home Internet)"]
        FA["Friend A\n(RTX 4060, Windows)"]
        FB["Friend B\n(M3 Mac, macOS)"]
    end

    subgraph Lab["College Lab (Zone: lab-cs1, 1 Gbps Ethernet)"]
        L1["Lab PC 01 (LAN Seed / Gateway)"]
        L2["Lab PC 02..N (Weak CPU / iGPU / SSD)"]
        L3["Lab GPU PC (RTX / Leader)"]
        L1 <-->|"~0.3 ms LAN"| L2
        L2 <-->|"~0.3 ms LAN"| L3
        L1 <-->|"~0.3 ms LAN"| L3
    end

    Client <-->|"HTTPS / WSS"| Ctrl
    FA <-->|"HTTPS / WSS"| Ctrl
    FB <-->|"HTTPS / WSS"| Ctrl
    L3 <-->|"HTTPS / WSS"| Ctrl

    Client <-.->|"E2EE Iroh QUIC / Port-443 Fallback"| L3
    Client <-.->|"E2EE Iroh QUIC"| FA
    FA <-.->|"Direct Pipeline Hop"| FB
```

### Mandatory Scaling & Performance Rules
1. **Zone-Aware Model Placement:** Pack tightly coupled LLM layers inside the **same LAN zone** (`~0.3 ms` hop) before crossing the internet (`~30–60 ms` hop).
2. **LAN-First Content-Addressed Weight Seeding:** Download a 25–300 GB model **once** into a zone using BLAKE3 chunks; every sibling lab PC pulls over **1 Gbps LAN** instead of saturating campus internet.
3. **Every Weak PC Pulls Weight (Automatic Hardware Tiering):**
   - **Tier 0 (Old/Weak Lab PC, 4–8 GB RAM, no dGPU):** BLAKE3 model/dataset LAN seeder, encrypted backup shards, data tokenization/cleaning, OCR, FFmpeg/CPU Blender chunks, `Wasmtime` tasks, `sccache` compilation, RL reward checks.
   - **Tier 1 (iGPU / 8–16 GB RAM):** All Tier 0 + small model inference (3B–8B), Whisper transcription, embeddings, RAG indexing, QuickSync/AMF video encode.
   - **Tier 2 (RTX / Apple Silicon, 16–64 GB):** LLM MoE pipeline shards (`Qwen4-35B-A3B`, `GLM-5.3-Flash`, `DeepSeek-V4.1 Flash`), image/video gen, OptiX/Metal Blender frames, `NVENC`, LoRA/`DiLoCo` training workers.
   - **Tier 3 (24 GB+ VRAM Rig):** LLM prefill/coordinator node, training aggregator, optional remote desktop (`Sunshine`).
4. **Firewall Survival Ladder:** Direct LAN (`mDNS`) → `Iroh` QUIC UDP hole punching → Outbound-only **TLS 1.3 WebSocket/WebTransport on Port 443** (E2EE so relay sees only opaque ciphertext; survives strict college proxies/CGNAT/NAT4).

---

## 4. Exact Technology Stack

| Component | Technology | Why |
| :--- | :--- | :--- |
| **Core Agent & Coordinator** | **Rust** (`tokio`, `axum`, `sqlx` + SQLite) | Single static binary per OS, ~20–35 MB idle RAM, safe concurrency. |
| **Desktop / Tray UI** | **Tauri 2** (React + TypeScript + Vite) | Tiny installer using OS webview; native system tray + kill switch. |
| **P2P Transport & Crypto** | **`Iroh`** (QUIC + TLS 1.3 + Ed25519 keys) + **WSS/443 relay** | No admin VPN driver required, multiplexed streams, connection migration, full E2EE. |
| **LLM Engine (Managed Subprocess)** | **`llama.cpp`** (`llama-server` + `rpc-server`, CUDA / Metal / Vulkan builds) | Cross-vendor support (NVIDIA, AMD, Intel, Apple Silicon). **CRITICAL:** bind `rpc-server` strictly to `127.0.0.1` and tunnel all traffic over encrypted `Iroh` streams (native `ggml-rpc` has no auth or encryption!). |
| **Media & 3D Runners** | **FFmpeg** + **Blender headless** | Instant cross-platform chunkable workloads with near-linear speedup on weak PCs. |
| **General Safe Sandbox** | **`Wasmtime` (WASI)** + optional **Rootless Docker/Podman** | Sub-millisecond cold start, strong capability sandbox for arbitrary CPU jobs across Win/Mac/Linux. |
| **Storage / Weight Cache** | **BLAKE3 chunk store** + **AES-256-GCM** + **Reed-Solomon erasure coding** | Deduplication, resumable LAN seeding, zero-knowledge encrypted friend vault (`k-of-n` survives offline laptops). |
| **Optional Training Stack** | Python worker plugin (**PyTorch + LoRA + `DiLoCo` / `CocktailSGD`**) | Infrequent compressed outer syncs; weak PCs feed tokenized batches & run evals. |
| **Observability** | Structured local audit log + OpenTelemetry-style metrics in tray UI | Shows exact CPU/GPU%, temps, watts est., bytes transferred, and who ran every job. |

---

## 5. Repository Layout (Inside `F:\Meshpool`)

```text
F:\Meshpool\
├── IMPLEMENTATION_PLAN.md      # This file
├── Cargo.toml                  # Rust workspace root (create in Phase 1)
├── crates/
│   ├── mesh-core/              # NodeCard, JobSpec, TaskLease, BlobChunk, Ed25519 auth, errors
│   ├── mesh-net/               # Iroh QUIC transport, mDNS LAN discovery, WSS-443 fallback
│   ├── mesh-blob/              # BLAKE3 chunk store, LAN-first peer fetch, AES-GCM + Reed-Solomon
│   ├── mesh-guard/             # AC/battery, idle detection, temp/CPU/GPU/upload caps, schedule, audit log
│   ├── mesh-scheduler/         # Tiering, zone-aware LLM layer split, work-stealing, straggler hedging
│   ├── mesh-runners/           # Managed llama.cpp RPC, OpenAI /v1 proxy, FFmpeg, Blender, Wasmtime, DiLoCo
│   ├── mesh-agent/             # Headless daemon binary (runs on laptops & lab PCs)
│   └── mesh-coordinator/       # Lightweight axum + SQLite signaling, approvals, queue & E2EE relay
├── apps/
│   └── desktop/                # Tauri 2 tray app + React dashboard
├── scripts/
│   └── phase0-bench/           # Quick LAN/WAN RTT, throughput & llama.cpp RPC benchmark script
└── docs/
    ├── lab-admin-guide.md      # Permission, security, schedule & power sheet for college IT approval
    └── security-model.md       # Threat model, token lifetimes, runner sandboxing & revocation
```

---

## 6. Core Data Contracts & Security Invariants

### Core Schemas (`mesh-core`)
- **`NodeCard`:** `{ node_id (Ed25519), pool_id, role (owner|friend|contributor|lab), zone_id, status, last_seen, caps: { cpu_cores, arch, os, ram_free_mb, ssd_quota_mb, gpu_vendor, vram_free_mb, backend (cuda|metal|vulkan|cpu), encoders[], runners[] }, guardrails: { ac_only, min_battery_pct, idle_only, max_cpu_pct, max_gpu_pct, max_temp_c, max_upload_mbps, schedule_cron }, net: { public_ip_hash, rtt_ms_map, up_mbps, down_mbps } }`
- **`JobSpec`:** `{ job_id, owner_id, pool_id, runner (llm_serve|blender|ffmpeg|wasm|vault|train_diloco|sccache|docker), model_id?, input_hashes[], requirements: { min_tier, min_vram_mb, min_ram_mb, prefer_zone }, priority, split_policy }`
- **`TaskLease`:** `{ task_id, job_id, node_id, capability_token, lease_expires_at, attempt, status (queued|leased|running|done|failed|cancelled), output_hashes[], metrics: { duration_ms, peak_ram_mb, avg_gpu_pct, bytes_up, bytes_down } }`
- **`BlobManifest`:** `{ root_blake3, total_bytes, chunk_size, encrypted, erasure?: { k, n }, chunk_holders: map<hash, node_id[]> }`

### Non-Negotiable Security & Ownership Invariants
1. **Owner Always Wins:** Local guardrails (idle, AC power, battery floor, temp cap, quiet hours, instant kill switch) ALWAYS preempt remote jobs immediately—no remote override.
2. **Never Expose Raw RPC Ports:** `llama.cpp` `rpc-server` and internal worker endpoints bind to `127.0.0.1` only; cross-machine traffic traverses authenticated E2EE `Iroh`/WSS tunnels.
3. **Explicit Typed Runners by Default:** No arbitrary shell execution on peers; only signed, allowlisted runners (`llm_serve`, `ffmpeg`, `blender`, `wasm`, `vault`) run unless the host owner manually enables isolated `docker` jobs.
4. **Short-Lived Capability Tokens:** Every `TaskLease` carries an Ed25519-signed token scoped to one `job_id`, one `runner`, max runtime, and max resource cap.
5. **Client-Side Encryption for Private Vault:** AES-256-GCM encryption + Reed-Solomon sharding happen *before* chunks leave the owner's laptop.
6. **Complete Auditability & Clean Revoke:** Every node records who ran what, when, and how much resource it used; revoking a node rotates pool membership immediately.

---

## 7. Step-by-Step Implementation Roadmap & Acceptance Criteria

### Phase 0 — Reality Check Benchmark *(1 Weekend, No App Yet)*
- **Build:** `scripts/phase0-bench/` measuring real RTT, upload/download Mbps, and packet loss across your 3 laptops (and any approved lab LAN test pair).
- **Test:** Run `llama.cpp` `rpc-server` over Tailscale with **`Qwen4-35B-A3B` (`Q4_K_M`, ~24–25 GB)** across your laptops.
- **Pass Criteria:** Record baseline `tok/s`, TTFT, memory usage, and lid-close behavior to calibrate the scheduler weights.

### Phase 1 — Core App MVP: Connect, Guard, Cache, Batch *(2–3 Weeks)*
- **Build:**
  - `mesh-core`, `mesh-net` (`Iroh` + mDNS LAN + WSS-443 fallback), `mesh-coordinator` (`axum` + SQLite), `mesh-guard`, `mesh-blob` (BLAKE3 LAN-first cache), `mesh-agent`, and `apps/desktop` (Tauri 2 tray + Join/Approve UI).
  - First work-stealing batch runners: **`ffmpeg`** + **`blender`** (plus speculative straggler hedging for slow PCs).
- **Acceptance Tests:**
  - Install on 3 laptops (Windows/Mac/Linux mix) → approve join in 1 click → auto-profile completes `<10s`.
  - Submit 100-frame `.blend` or 4K video → achieves **~2.3–2.9× speedup** across 3 laptops.
  - **Chaos test:** Close 1 laptop lid mid-render → lease expires, task re-dispatches to another node, job completes **100% cleanly**.
  - Owner presses **Snooze / Kill Switch** → process stops within `<1s`.

### Phase 2 — Pooled Frontier LLM Engine *(2–3 Weeks)*
- **Build:**
  - Managed `llama.cpp` (`rpc-server` + `llama-server`) wrapper inside encrypted `Iroh` tunnel (`127.0.0.1`-only bind).
  - **Automatic Frontier Model Selector** (picks `Qwen4-35B-A3B` / `GLM-5.3-Flash` / `DeepSeek-V4.1 Flash` / `Kimi K2.5` based on live pooled free VRAM+RAM and LAN zone).
  - **Zone-Aware Halda-style Layer Splitter** (weighted by free VRAM, RAM bandwidth, RTT).
  - **BLAKE3 LAN-First Model Seeder** (1 download per lab/home zone!).
  - Local **OpenAI-compatible `/v1` API** (`http://localhost:8080/v1`) + built-in chat UI + streaming token output + standby failover on node drop.
- **Acceptance Tests:**
  - Connect **Cursor / Open WebUI / curl** to `http://localhost:8080/v1` and chat seamlessly with **`Qwen4-35B-A3B`** across 3 friends' laptops with zero manual IP/CLI flags.
  - Add a simulated/real LAN zone of 10–25 PCs → automatically recommends and runs **`GLM-5.3-Flash`** or **`Kimi K2.5` / `DeepSeek-V4.1 Flash`** while downloading weights from the internet **only once**.

### Phase 3 — College Lab Scale, Weak-PC Power & Vault *(2–4 Weeks)*
- **Build:**
  - **Lab Admin Dashboard:** bulk approval, quiet-hours schedule (`9 PM–7 AM`), global pause, zone leader gateway (1 outbound link for 40 PCs), per-user quotas, watt/thermal estimates, exportable audit log.
  - **`Wasmtime` Sandbox Runner** (safe arbitrary jobs on weak Tier 0 PCs).
  - **Private Encrypted Vault** (`AES-256-GCM` + `k-of-n` Reed-Solomon erasure coding).
  - **Shared `sccache` / build cache endpoint** for developer teams.
  - **RAG / Shared Vector & KV-Prefix Cache** (`LMCache`-style concept so documents parsed once stay instant across the pool).
- **Acceptance Tests:**
  - Load test `mesh-coordinator` with **200 simulated nodes** (churn, heartbeats, work stealing, stragglers).
  - Real lab soak test (with written IT permission): 20–40 mixed/weak PCs run off-hours queue cleanly with zero interference during class hours.

### Phase 4 — Collaborative Training & Power-User Add-ons *(Ongoing)*
- **Build:**
  - **`DiLoCo` / `CocktailSGD` LoRA Fine-Tuning Runner** (Tier 2–3 GPUs do local steps + compressed outer sync; Tier 0–1 weak CPUs handle tokenization, cleaning, and RL/eval checks!).
  - Optional **Rootless Docker/Podman runner** (explicit owner opt-in).
  - Optional **WebGPU + WebRTC Browser Worker** (zero-install temporary helper tab).
  - Optional **Cloud Frontier API Bridge** (fallback for rare 2.8T/1M-context queries while keeping local RAG private).
  - Optional **Sunshine/Moonlight**, **USB/IP**, and **WireGuard Exit-Node** plugins.
  - Optional **`TOPLOC`-style activation verification** if ever expanded beyond trusted groups.

---

## 8. Key Risks & Mitigations

| Risk | Impact | Mitigation Built Into Plan |
| :--- | :--- | :--- |
| **Strict college firewall blocks UDP / P2P** | Nodes stuck offline | Outbound-only **TLS/WSS Port-443 relay** fallback tested in Phase 1. |
| **Campus IT rejects unauthorized software** | Disciplinary / account ban | Written IT permission + **Lab Admin Mode** (`docs/lab-admin-guide.md`) with schedule, caps, zero open ports, audit log. |
| **Friends uninstall due to fan noise / lag / battery drain** | Pool shrinks | Strict **AC-only + idle-only + temp cap + instant snooze** defaults on day 1. |
| **20–300 GB model downloads saturate home/campus ISP** | Slow start, ISP throttling | **One download per zone** + BLAKE3 LAN peer seeding + persistent LRU SSD cache. |
| **1 laptop closes mid-LLM session** | Generation crashes | Heartbeat lease timeout + zone-aware re-sharding + standby slice fallback + clean error surface. |
| **Windows SmartScreen / macOS Gatekeeper warnings** | Hard onboarding | Code-sign release binaries before broad friend/lab rollout. |
| **Power cost of overnight labs** | Unexpected bill | Schedule window + watt/utilization cap reported to Lab Admin. |

---

## 9. Definition of "Done" (Final Success Target)

MeshPool succeeds when **you and your friends (and any approved lab)** install **one app**, click **Join → Approve**, and without ever opening a terminal or router setting can:
1. Hit `http://localhost:8080/v1` and run a **frontier-class local open-weight model** automatically scaled to the online hardware (**`Qwen4-35B-A3B`** on 3 laptops → **`GLM-5.3-Flash` / `DeepSeek-V4.1 Flash` / `Kimi K2.5`** on a lab).
2. Render high-frame **Blender** scenes and transcode videos dramatically faster using every idle CPU/iGPU/GPU—even old Tier 0 PCs.
3. Survive real-world laptop lid closes, Wi-Fi switches, and strict firewalls gracefully.
4. Keep every host machine completely safe, cool, quiet, and under its owner's full control.

---

## 10. Immediate Next Action

To kick off implementation in `F:\Meshpool`:
1. Create **`docs/lab-admin-guide.md`** (so you can request written college lab permission early if desired).
2. Scaffold **`scripts/phase0-bench/`** + run the 3-laptop benchmark (`Qwen4-35B-A3B` on `llama.cpp` RPC + RTT/bandwidth matrix).
3. Initialize the **Phase 1 Rust workspace** (`Cargo.toml`, `mesh-core`, `mesh-coordinator`, `mesh-agent`, `mesh-net`, `apps/desktop`).

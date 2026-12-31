# MeshPool — Complete User, Connection, Admin & Debugging Manual

> **Version:** 0.1.0 | **Location:** `F:\Meshpool\docs\MANUAL.md`  
> Everything you, your friends, and a college lab administrator need to **install, connect, run AI/renders/vault/training, use optional add-ons, and debug any issue**.

---

## Table of Contents
1. [How MeshPool Works (1-Minute Mental Model)](#1-how-meshpool-works)
2. [Supported Devices & Hardware Tiers](#2-supported-devices--hardware-tiers)
3. [Quick Start — Single Machine (5 Minutes)](#3-quick-start--single-machine)
4. [Connecting Friends' Laptops (LAN & Internet)](#4-connecting-friends-laptops)
5. [Connecting Phones, Tablets & Chromebooks (Zero Install)](#5-connecting-phones-tablets--chromebooks)
6. [Using MeshPool with Cursor, VS Code, Open WebUI & `curl`](#6-using-meshpool-with-ai-tools)
7. [Running Frontier Local Models (`llama.cpp`)](#7-running-frontier-local-models-llamacpp)
8. [Running Workloads (Blender, FFmpeg, Wasm, Vault, sccache, DiLoCo)](#8-running-workloads)
9. [Optional Power-User Add-ons](#9-optional-power-user-add-ons)
10. [College Lab Admin Mode (Written IT Approval Required)](#10-college-lab-admin-mode)
11. [Complete CLI & API Reference](#11-complete-cli--api-reference)
12. [Debugging & Troubleshooting Playbook](#12-debugging--troubleshooting-playbook)
13. [Verification & Clean Uninstall](#13-verification--clean-uninstall)

---

## 1. How MeshPool Works

| Component | Default Port | Role |
| :--- | :---: | :--- |
| **`mesh-coordinator`** | `9000` (HTTP/WS) | Tiny control plane (SQLite WAL): pools, invite codes, join approvals, task queue, signed capability tokens, lease reaper (lid-close recovery), opaque E2EE `/ws/relay`, BLAKE3 blob/manifest cache, `sccache`, prefix cache, DiLoCo training rounds. |
| **`mesh-agent`** | `8080` (HTTP) | Runs on every laptop/PC/lab machine. Profiles hardware in `<1s`, enforces Owner-Always-Wins guardrails, verifies Ed25519 tokens before running jobs, exposes OpenAI-compatible `http://localhost:8080/v1` and `/local/*` kill switch. |
| **Dashboard UI (`apps/desktop`)** | `5173` (dev) | React + TypeScript dashboard + zero-install phone/browser worker at `/worker.html`. |
| **Managed `llama-server` / `rpc-server`** | `127.0.0.1` only | Raw model inference engine — **never exposed directly to LAN/public Wi-Fi**. |

**Default local data folder:**
- Windows: `%LOCALAPPDATA%\MeshPool\` (`identity.key`, `audit.jsonl`)
- macOS: `~/Library/Application Support/MeshPool/`
- Linux: `~/.local/share/MeshPool/`

---

## 2. Supported Devices & Hardware Tiers

| Device / Spec | Auto Tier | What It Contributes |
| :--- | :---: | :--- |
| Phone / Tablet / Chromebook / Browser tab | **Tier 0** | Zero-install `/worker.html` safe math, tokenization, hashing; auto-pauses `<25%` unplugged battery. |
| Old/weak PC (`4–8 GB` RAM, no dGPU), SBC/Pi | **Tier 0** | BLAKE3 LAN seeder, encrypted vault shards, CPU FFmpeg/Blender chunks, safe `wasm` jobs. |
| Laptop/PC w/ iGPU or `8–16 GB` RAM | **Tier 1** | All Tier 0 + small models, embeddings, Whisper, QSV/AMF video encode. |
| RTX / Apple Silicon (`4–64 GB`, dGPU) | **Tier 2** | MoE LLM pipeline shards (`Qwen4-35B-A3B`, `GLM-5.3-Flash`, `DeepSeek-V4.1 Flash`), NVENC/Metal/OptiX, LoRA/DiLoCo workers. |
| `24 GB+` VRAM workstation | **Tier 3** | LLM prefill/coordinator, training aggregator, optional Sunshine streaming rig. |

**Auto-Selected Frontier Model Ladder:**
- `< 24 GB` usable: `Qwen Local 8B (Q4_K_M)`
- `24–109 GB` (3 friends' laptops): **`Qwen4-35B-A3B`** (`3B` active, Apache 2.0)
- `110–239 GB` (10–15 lab PCs): **`GLM-5.3-Flash`** (`18B` active / `320B` total)
- `240–299 GB` (20–30 lab PCs): **`Kimi K2.5`** (`32B` active / `1T` total)
- `300–609 GB` (25–35 lab PCs): **`DeepSeek-V4.1 Flash`** (`8B/16B` active / `552B` total)
- `610 GB+` (50–100+ lab PCs): **`Kimi K3`** (`104B` active / `2.8T` total)

---

## 3. Quick Start — One-Click Windows Installer (Recommended!)

Just like installing a Brother printer driver:

1. Double-click **`F:\Meshpool\dist-installer\MeshPool-Setup.exe`** (`9.74 MB`, self-contained — **no Node.js, Python, or Admin password needed!**).
2. Click **Next → Accept terms → Choose Mode**:
   - **Owner / Host PC** *(starts Coordinator + Agent + Dashboard UI)*
   - **Friend Laptop / Contributor** *(joins an existing pool)*
   - **College Lab PC** *(Lab Admin Mode: `21:00–07:00`, idle/AC only)*
3. Click **Next → Install → Finish**.
   - Automatically extracts binaries, builds `config.json`, runs the silent hardware profiler, creates **Desktop** & **Start Menu** shortcuts, and creates `Uninstall-MeshPool.cmd`.
4. **System Tray Icon** gives instant access to: **Open Dashboard** (`http://127.0.0.1:5173`), **Open Phone/Browser Worker** (`/worker.html`), **Copy OpenAI `/v1` URL**, **Snooze / Kill Switch (`<1s`)**, **Resume Node**, **Open Manual**, and **Quit**.

*(Rebuild the installer anytime via `powershell -ExecutionPolicy Bypass -File .\installer\build-installer.ps1`. For silent lab deployment, see [installer/README.md](../installer/README.md).)*

### Developer Launch (From Source, 3 Terminals)

### Prerequisites
- Rust toolchain (`cargo --version`) — already verified on `x86_64-pc-windows-gnu`
- Node.js 18+ (`npm --version`)
- Optional: `ffmpeg`, `blender`, `llama-server`

### Launch (3 Terminals)

**Terminal 1 — Coordinator:**
```powershell
cd F:\Meshpool
cargo run -p mesh-coordinator -- --listen 127.0.0.1:9000 --db meshpool.db
```

**Terminal 2 — Agent (your PC):**
```powershell
cd F:\Meshpool
# Optional: check your detected GPU/tier first
cargo run -p mesh-agent -- profile

# Create a pool and copy the returned pool_id
cargo run -p mesh-agent -- create-pool --coordinator http://127.0.0.1:9000 --name "MyPool"

# Run the node agent (--allow-active-desktop lets it run while you use the laptop)
cargo run -p mesh-agent -- run --coordinator http://127.0.0.1:9000 --pool <POOL_ID> --zone home --allow-active-desktop
```

**Terminal 3 — Dashboard UI:**
```powershell
cd F:\Meshpool\apps\desktop
npm install
npm run dev
```
Open **`http://localhost:5173`** → **Nodes & Admin** → paste your `<POOL_ID>`.

---

## 4. Connecting Friends' Laptops

### Option A — Same Wi-Fi / College LAN (Fastest, ~0.3 ms RTT)
1. Coordinator host listens on LAN IP (only on trusted LAN / Tailscale):
   ```powershell
   cargo run -p mesh-coordinator -- --listen 0.0.0.0:9000 --db meshpool.db
   ```
2. Owner generates an invite code:
   ```powershell
   cargo run -p mesh-agent -- invite --coordinator http://127.0.0.1:9000 --pool <POOL_ID> --role friend
   ```
   *(Or click **Generate Invite** in Dashboard → **Nodes & Admin**.)*
3. Friend runs on their laptop:
   ```bash
   mesh-agent join --coordinator http://<HOST_LAN_IP>:9000 --code MESH-XXXX-YYYY --zone home --name "Friend-RTX"
   ```
4. Owner clicks **Approve Friend** in **Nodes & Admin** (or CLI: `mesh-agent approve --coordinator ... --pool <POOL_ID> --request <REQ_ID> --role friend`).
5. Friend starts agent:
   ```bash
   mesh-agent run --coordinator http://<HOST_LAN_IP>:9000 --pool <POOL_ID> --zone home
   ```

### Option B — Friends Over the Internet (Zero Port Forwarding)
- **Recommended:** Install **Tailscale** on each laptop, then use the host's `100.x.y.z` Tailscale IP in `--coordinator http://100.x.y.z:9000`.
- **Strict Campus Firewall / CGNAT:** Host `mesh-coordinator` behind HTTPS/TLS on port `443` (e.g., Caddy / Cloudflare Tunnel / Fly.io). Nodes connect **outbound-only** over port `443` WSS (`/ws/relay`), which carries opaque X25519 + AES-256-GCM ciphertext.

---

## 5. Connecting Phones, Tablets & Chromebooks (Zero Install!)

1. Start Dashboard (`npm run dev -- --host` so phones on the same Wi-Fi can open it).
2. On the phone/tablet/Chromebook browser, open:
   ```text
   http://<YOUR_LAN_IP>:5173/worker.html
   ```
3. Enter the Coordinator URL (`http://<YOUR_LAN_IP>:9000`) and your `<POOL_ID>`.
4. Tap **Join & Start Helping**:
   - Auto-detects `phone` / `tablet` / `browser`, CPU cores, RAM estimate, WebGPU availability, and battery level.
   - Automatically pauses when unplugged and battery drops below **25%**.
   - Runs only safe sandboxed compute (tokenization/hashing/dot-products) — zero shell access.
   - Tap **Stop Immediately** to halt instantly.

---

## 6. Using MeshPool with AI Tools

Any OpenAI-compatible client plugs straight into **`http://localhost:8080/v1`**:
- **Base URL:** `http://localhost:8080/v1`
- **API Key:** `meshpool-local` (ignored locally; never leaves your PC)
- **Model:** leave blank (auto-selects strongest online model!) or use `qwen4-35b-a3b-q4_k_m`

### Quick `curl` Test (Non-Streaming & Streaming SSE)
```bash
# List models + live pool recommendation
curl http://127.0.0.1:8080/v1/models

# Non-streaming chat
curl http://127.0.0.1:8080/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"messages":[{"role":"user","content":"Hello MeshPool!"}],"stream":false}'

# Live SSE streaming chat
curl -N http://127.0.0.1:8080/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"messages":[{"role":"user","content":"Stream a test!"}],"stream":true}'
```

---

## 7. Running Frontier Local Models (`llama.cpp`)

> **SECURITY RULE:** Always bind `rpc-server` and `llama-server` to **`127.0.0.1`**. Never expose raw `rpc-server` on `0.0.0.0` (native `ggml-rpc` has no auth or encryption!).

1. Benchmark your network matrix first:
   ```bash
   # On each remote peer
   python scripts/phase0-bench/bench_network.py --serve --port 49150
   # On coordinator laptop
   python scripts/phase0-bench/bench_network.py --peers 100.64.0.2:49150,100.64.0.3:49150 --out net.json
   ```
2. Start `llama-server` locally on `127.0.0.1:8081` (with `--rpc` pointing over your encrypted Tailscale or MeshPool tunnel):
   ```bash
   llama-server -m ./models/Qwen4-35B-A3B-Q4_K_M.gguf --host 127.0.0.1 --port 8081 -c 8192 -ngl 99
   ```
3. Launch `mesh-agent` pointing to it:
   ```powershell
   mesh-agent run --coordinator http://127.0.0.1:9000 --pool <POOL_ID> --llama-url http://127.0.0.1:8081
   ```
   `mesh-agent` automatically **rejects** plain-HTTP non-loopback URLs with `502 Bad Gateway`!

---

## 8. Running Workloads

### Blender Headless Frame-Range Render
```powershell
mesh-agent submit --coordinator http://127.0.0.1:9000 --pool <POOL_ID> `
  --title "Scene Render" --runner blender `
  --params '{"blend_file":"F:/scenes/demo.blend","frame_start":1,"frame_end":100,"chunk_size":10}'
```
*(Add `"dry_run":true` to test scheduling without invoking Blender.)*

### FFmpeg Video Transcoding (Time Segments)
```powershell
mesh-agent submit --coordinator http://127.0.0.1:9000 --pool <POOL_ID> `
  --title "4K Transcode" --runner ffmpeg `
  --params '{"input_path":"in.mp4","output_path":"out_seg.mp4","duration_secs":120,"segment_secs":15,"codec":"libx264"}'
```

### Safe Sandboxed Compute (`wasm` — runs on PCs & phones!)
```powershell
mesh-agent submit --coordinator http://127.0.0.1:9000 --pool <POOL_ID> `
  --title "Vector Score" --runner wasm `
  --params '{"op":"dot_product","a":[1.0,2.0,3.0],"b":[4.0,5.0,6.0]}'
```

### Encrypted Private Vault (`AES-256-GCM` + `Reed-Solomon 3-of-5`)
```powershell
# Encrypt client-side & upload 5 shards (save the printed key_hex_keep_secret!)
mesh-agent vault-put --coordinator http://127.0.0.1:9000 --pool <POOL_ID> --file secret.pdf

# Reconstruct & decrypt even if 2 of 5 shards/laptops are offline!
mesh-agent vault-get --coordinator http://127.0.0.1:9000 --pool <POOL_ID> `
  --object-id <OBJECT_ID> --key-hex <KEY_HEX> --out recovered.pdf
```

### Audit Log Export (CSV or JSON)
```powershell
mesh-agent export-audit --coordinator http://127.0.0.1:9000 --pool <POOL_ID> --format csv > audit.csv
```

---

## 9. Optional Power-User Add-ons

All optional add-ons are **OFF by default** and require explicit local owner opt-in:
- **Rootless Docker/Podman Runner:** Runs strictly with `--rm --network=none --read-only --security-opt no-new-privileges --user 1000:1000` only when `allow_docker = true`.
- **Hybrid Cloud Frontier API Fallback:** Set `MESHPOOL_CLOUD_API_KEY=<key>` and pass an **`https://`** endpoint via `--llama-url`. Keys are **never** sent over plain HTTP.
- **WireGuard Exit Node / Sunshine-Moonlight / USB-IP Config Generators:**
  ```powershell
  mesh-agent addon-config --kind wireguard --peer-ip 100.64.0.10
  mesh-agent addon-config --kind sunshine  --peer-ip 100.64.0.10
  mesh-agent addon-config --kind usbip     --peer-ip 100.64.0.10
  ```
- **TOPLOC Activation Verification:** `mesh_core::ActivationProof::compute()` / `verify_against()` lets coordinators check top-`k` layer activation hashes against untrusted inference workers.
- **Native Tauri 2 System Tray App:** Source is ready in `apps/desktop/src-tauri/` (`Cargo.toml`, `build.rs`, `src/main.rs`, `tauri.conf.json`). To build an `.msi`/`.dmg`/`.AppImage`, install Tauri CLI (`npm install -D @tauri-apps/cli`) and run `npx tauri build` (on Windows, ensure MSVC Build Tools + WebView2 are installed).

---

## 10. College Lab Admin Mode

> **Never install on campus PCs without written IT permission.** Print and sign [lab-admin-guide.md](lab-admin-guide.md) first.

```powershell
# Launch with strict Lab Admin defaults (21:00–07:00, idle-only, AC-only, 60% CPU, 78°C cap)
mesh-agent run --coordinator https://mesh.example.edu --pool <POOL_ID> --zone lab-cs1 --lab-admin
```
Dashboard controls (**Nodes & Admin**): **Bulk Approve All as Lab Nodes**, **Global Lab Pause**, **Resume Pool**, **Hedge Stragglers**, **Revoke**, **Est. Power / 10h kWh**, **Campus Bandwidth Saved %**, and **Export Audit CSV**.

---

## 11. Complete CLI & API Reference

### `mesh-agent` Subcommands
| Command | Purpose |
| :--- | :--- |
| `profile` | Silent `<1s` hardware profiler, tier classification & model recommendation |
| `run` | Start daemon, heartbeat/claim loop, and local `http://localhost:8080/v1` API |
| `create-pool` | Create a new pool on the coordinator |
| `invite` | Generate short invite code (`MESH-XXXX-YYYY`) |
| `join` | Submit signed `NodeCard` join request |
| `approve` | Approve pending join request with role (`owner`/`friend`/`contributor`/`lab`) |
| `submit` | Submit `blender`, `ffmpeg`, `wasm`, or `vault` job |
| `vault-put` / `vault-get` | Client-side `AES-256-GCM` + `Reed-Solomon k-of-n` upload/recovery |
| `export-audit` | Export coordinator audit log (`csv` / `json`) |
| `addon-config` | Generate safe config snippet (`wireguard`, `sunshine`, `usbip`) |

### Key `mesh-coordinator` Routes
- Health & Pools: `GET /health`, `POST /api/pools`, `GET /api/pools/:id`, `POST /api/pools/:id/pause`
- Onboarding: `POST /api/pools/:id/invites`, `POST /api/join`, `POST /api/workers/browser/register`, `GET /api/pools/:id/requests`, `POST /api/pools/:id/requests/:rid/approve`, `POST /api/pools/:id/requests/bulk-approve`
- Nodes & Telemetry: `GET /api/pools/:id/nodes`, `POST /api/pools/:id/nodes/:nid/revoke`, `POST /api/heartbeat`, `GET /api/pools/:id/telemetry-summary`
- Jobs & Leases: `POST /api/jobs`, `GET /api/pools/:id/jobs`, `GET /api/jobs/:jid`, `POST /api/jobs/:jid/cancel`, `POST /api/tasks/claim`, `POST /api/tasks/:tid/heartbeat`, `POST /api/tasks/:tid/complete`, `POST /api/tasks/:tid/fail`
- Resilience & AI: `GET /api/pools/:id/stragglers`, `POST /api/pools/:id/hedge-stragglers`, `GET /api/pools/:id/model-recommendation`, `GET /api/pools/:id/layer-plan`
- Cache, Vault & Training: `PUT/GET /api/blobs/:hash`, `POST /api/manifests`, `GET /api/manifests/:root`, `PUT/GET /api/sccache/:key`, `POST /api/vault/objects`, `POST /api/cache/prefix`, `POST /api/training/rounds`, `POST /api/training/rounds/:rid/pseudo-gradient`
- Audit & Relay: `GET /api/pools/:id/audit`, `GET /api/pools/:id/audit/export?format=csv`, `WS /ws/relay?pool_id=...&node_id=...`

### Local `mesh-agent` Routes (`http://127.0.0.1:8080`)
- `GET /v1/models`, `POST /v1/chat/completions` (OpenAI-compatible, streaming SSE + non-streaming)
- `GET /local/status`, `POST /local/snooze`, `POST /local/kill`, `POST /local/resume`

---

## 12. Debugging & Troubleshooting Playbook

| Symptom / Error | Likely Cause | Fix |
| :--- | :--- | :--- |
| **`Connection refused` on port `9000` or `8080`** | Coordinator or agent not running, or port in use | Run `curl http://127.0.0.1:9000/health` and `curl http://127.0.0.1:8080/local/status`. Pass `--listen 127.0.0.1:9001` if port `9000` is busy. |
| **Tasks stay `queued` forever** | Local guardrail blocking execution (unplugged, not idle, outside quiet hours, or snoozed) | Check `curl http://127.0.0.1:8080/local/status` → inspect `guardrails`. Pass `--allow-active-desktop` for foreground testing, or press **Resume Pool** / **Resume Node**. |
| **`403 node has been revoked`** | Owner revoked this `node_id` | Re-join using a fresh invite code (or delete `identity.key` in `%LOCALAPPDATA%\MeshPool` to generate a new node identity). |
| **`502 Refusing non-loopback plain-HTTP upstream llama-server`** | `--llama-url` points to a non-loopback `http://` IP | Bind `llama-server` to `127.0.0.1` and tunnel over Tailscale/E2EE, **or** use an `https://` endpoint. |
| **`missing blend_file parameter`** | Blender job submitted without `blend_file` and without `"dry_run":true` | Include `"blend_file":"path/to/file.blend"` or `"dry_run":true`. |
| **GPU not detected (`backend: cpu`)** | `nvidia-smi` not on `PATH` or drivers outdated | Run `nvidia-smi` in terminal; verify NVIDIA drivers are installed. |
| **Phone cannot open `/worker.html`** | Vite bound to `localhost` only, or Windows Firewall blocking `5173`/`9000` | Start Vite with `npm run dev -- --host` and allow private-network access on port `5173` and `9000` (or use Tailscale). |
| **Friend's laptop closes lid mid-job** | Expected real-world event | Wait for lease TTL (default `30s`) — coordinator's background reaper automatically requeues the task and logs `task.lease_expired`! |
| **Slow PC holding up a batch job** | Straggler (`> 2×` median duration) | Click **Hedge Stragglers** in **Nodes & Admin** (or `POST /api/pools/:id/hedge-stragglers`). |
| **Checking exact logs** | Need history of what ran | Open `%LOCALAPPDATA%\MeshPool\audit.jsonl` or run `mesh-agent export-audit --format csv`. |
| **Backtracking codebase efficiently** | Don't want to read every file | Open [GRAPH_INDEX.md](GRAPH_INDEX.md) and [TASK_BOARD.md](TASK_BOARD.md) first. |

### Fast Diagnostic One-Liner (PowerShell)
```powershell
Write-Output "=== Health ==="; Invoke-RestMethod http://127.0.0.1:9000/health
Write-Output "=== Agent ===";  Invoke-RestMethod http://127.0.0.1:8080/local/status | ConvertTo-Json -Depth 4
Write-Output "=== Models ==="; Invoke-RestMethod http://127.0.0.1:8080/v1/models | Select-Object -ExpandProperty meshpool_recommendation
```

---

## 13. Verification & Clean Uninstall

### Run Full Verification Suite
```powershell
python scripts/build_graph_index.py          # Regenerate GRAPH_INDEX.md + graph.json
python scripts/verify_proofs_hypothesis.py   # Verify Theorems 1..7 + Monte Carlo tests
cargo test --workspace                       # Unit, integration, 200-node, E2EE, FFmpeg, SSE, TOPLOC, Docker tests
cd apps/desktop && npm run build             # TypeScript + Vite + worker.html production bundle
```

### Clean Uninstall (Zero Residue)
1. Click **Snooze / Kill Switch** (and **Revoke** the node in **Nodes & Admin**).
2. Stop `mesh-agent` and `mesh-coordinator` processes.
3. Delete `F:\Meshpool` (or installed binary) and `%LOCALAPPDATA%\MeshPool`.
4. Zero kernel drivers, VPN adapters, or inbound firewall rules remain.

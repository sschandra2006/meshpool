# MeshPool — GSD Task Board (Spec-Driven Execution Log)

> **Methodology:** GSD (spec → plan → wave execute → verify → document) + Ponytail (smallest clean correct diff, zero bloat) + Graphify-style local AST/symbol index (`docs/GRAPH_INDEX.md`).  
> **Backtracking Tip:** Read `docs/GRAPH_INDEX.md` (~80 lines) + this file before inspecting source files to save context tokens.

---

## Status Legend
- `[x]` Implemented & verified by automated test
- `[~]` Implemented (requires external hardware/binary not present on single laptop for full field test)
- `[ ]` Not started

## Phase 0 — Reality Check & Governance
- [x] `docs/lab-admin-guide.md` (IT permission sheet, off-hours schedule, zero inbound ports, sign-off)
- [x] `docs/security-model.md` (threat model, Ed25519 tokens, loopback RPC invariant, E2EE)
- [x] `scripts/phase0-bench/bench_network.py` (loopback verified: 0.43 ms RTT, 0% loss)
- [x] `scripts/phase0-bench/bench_llama_rpc.py` (syntax & dry-run verified)
- [~] Multi-laptop Tailscale/LAN `Qwen4-35B-A3B` field benchmark (requires 3 physical laptops + GGUF model)

## Phase 1 — Core App MVP (Connect, Guard, Cache, Batch)
- [x] `mesh-core`: `NodeCard` (incl. `device_kind`: desktop/laptop/lab_pc/phone/tablet/browser/sbc), `JobSpec`, `TaskLease`, `BlobManifest`, Ed25519 `SignedCapabilityToken`
- [x] `mesh-guard`: `<10s` silent hardware profiler (verified 669 ms on RTX 3050 laptop), AC/battery/idle/temp/CPU/GPU/schedule guardrails, `<1s` kill switch, JSONL audit log
- [x] `mesh-blob`: BLAKE3 chunk store, deduplication, LRU quota eviction (`evict_lru_to_quota`), LAN-first peer fetch planner, client-side AES-256-GCM + Reed-Solomon `k-of-n` vault
- [x] `mesh-net`: Transport ladder (`LanDirect` → `QuicP2p` → `WssRelay443`), X25519 + AES-256-GCM `RelayEnvelope`, loopback-only RPC bind invariant
- [x] `mesh-scheduler`: Zone-aware Halda-style layer splitter, Blender/FFmpeg/Wasm/Browser splitters, lease expiry, straggler hedging detector (`is_straggler` + coordinator `/hedge-stragglers`)
- [x] `mesh-runners`: Typed allowlisted runners + real FFmpeg transcoding test + **real subprocess `<1s` kill-switch preemption test** + OpenAI-compatible `/v1` router (loopback-only proxy check + insecure remote 502 block)
- [x] `mesh-coordinator`: `axum` + SQLite WAL control plane, invite/approve/bulk-approve/revoke (403 enforced on heartbeat & claim), task leasing with signed capability tokens, lease reaper (lid-close recovery), `/api/manifests`, `/stragglers`, `/hedge-stragglers`, `/ws/relay` opaque E2EE WebSocket relay
- [x] `mesh-agent`: Headless daemon CLI + local `http://localhost:8080/v1` API + `vault-put`/`vault-get`/`export-audit` CLI subcommands
- [x] `apps/desktop`: React + TypeScript + Vite dashboard (6 tabs, Lab Pause/Resume, Hedge Stragglers, Device-Kind matrix, Phone/Browser Worker launcher)
- [x] Native Tauri 2 system tray wrapper source (`apps/desktop/src-tauri/Cargo.toml`, `build.rs`, `src/main.rs`, `tauri.conf.json`) *(`.msi`/`.dmg` packaging requires `cargo tauri build` + OS WebView toolchain)*

## Phase 2 — Frontier LLM Engine & Live Proxying
- [x] Automatic frontier model ladder (`Qwen Local 8B` → `Qwen4-35B-A3B` → `GLM-5.3-Flash` → `Kimi K2.5` → `DeepSeek-V4.1 Flash` → `Kimi K3`)
- [x] Zone-aware Halda-style layer split API (`/api/pools/:pool_id/layer-plan`)
- [x] Live OpenAI `/v1/chat/completions` proxy forwarding to loopback `llama-server` when `--llama-url` is set (strictly rejects non-loopback raw RPC)
- [x] Content-addressed BLAKE3 HTTP blob cache (`/api/blobs/:hash`) & SQLite-persisted manifest registry (`/api/manifests`, `/api/manifests/:root_blake3`, `/api/pools/:pool_id/manifests`) for 1-download-per-zone seeding
- [x] Live SSE token streaming passthrough from upstream loopback `llama-server` (`openai_proxy_streams_live_sse_from_loopback_upstream` verified end-to-end)
- [x] Ed25519-signed LAN discovery beacon (`SignedLanBeacon`) & framed E2EE loopback RPC bridge helpers (`seal_stream_frame` / `open_stream_frame`)
- [~] Native `Iroh` QUIC UDP hole-punching crate integration (using X25519/AES-256-GCM E2EE port-443 WSS relay + signed LAN beacon helpers today; full WAN hole-punching requires external STUN/Iroh relay infra)

## Phase 3 — Lab Scale, Universal Devices (Phones/PCs/Browsers), Vault & Cache
- [x] **Universal Zero-Install Browser / Phone / Tablet Worker** (`apps/desktop/public/worker.html` + coordinator `/api/workers/browser/*` + WebGPU/battery/core auto-detection + real safe in-browser compute execution)
- [x] **Lab Admin Controls:** bulk join approval, global pause/resume, zone leader summary, power/watt/kWh estimate API, CSV & JSON audit export
- [x] **Safe Deterministic Compute Runner (`wasm`/sandbox tasks):** tokenization, text normalization, BLAKE3 batch verification, vector dot-product scoring (zero arbitrary shell)
- [x] **Shared Vault Registry + CLI (`vault-put` / `vault-get`)** with client-side AES-256-GCM + Reed-Solomon `k-of-n`
- [x] **Shared `sccache` / build object cache** (`/api/sccache/:key`)
- [x] **Shared RAG / KV-Prefix Cache Index** (`/api/cache/prefix`)
- [x] **200-Node Simulated Load & Chaos Integration Test** (200 mixed desktop/laptop/lab/phone/browser nodes, heartbeats, work-stealing, lid-close lease expiry recovery, straggler detection, revocation)

## Phase 4 — Collaborative Training & Mathematical Verification
- [x] **DiLoCo / Outer-Momentum LoRA Aggregator** (math + `mesh-scheduler::diloco_outer_step` + coordinator `/api/training/rounds/*` + convergence proof & test!)
- [x] **Mathematical Proofs Document** (`docs/MATHEMATICAL_PROOFS.md`) covering 8 core theorems
- [x] **Hypothesis & Statistical Property Testing Suite** (`scripts/verify_proofs_hypothesis.py`)
- [x] **Deterministic Code Knowledge Graph** (`scripts/build_graph_index.py` → `docs/GRAPH_INDEX.md` + `docs/graph.json`)
- [x] **Rootless Docker/Podman Runner** (`DockerRunner`, hardened `--network=none --read-only --security-opt no-new-privileges`, blocked unless owner sets `allow_docker = true`)
- [x] **TOPLOC-Style Activation Verification** (`mesh_core::ActivationProof::compute` / `verify_against` verified against tampering & drift)
- [x] **Hybrid Cloud Frontier API Bridge** (optional `MESHPOOL_CLOUD_API_KEY` bearer forwarding strictly over `https://`)
- [x] **Optional Add-on Config Generators** (`mesh-agent addon-config --kind wireguard|sunshine|usbip` — safe, non-privileged templates)
- [x] **Complete User, Connection, Admin & Debugging Manual** (`docs/MANUAL.md`)

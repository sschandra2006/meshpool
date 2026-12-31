# MeshPool

> **Ultra-simple cross-platform distributed AI & compute pool** connecting **laptops, PCs, college lab machines, phones, tablets, Chromebooks, and browser tabs** — governed safely with Owner-Always-Wins guardrails.

## Easiest Install (Windows Setup Wizard — 9.74 MB!)
Double-click **`dist-installer/MeshPool-Setup.exe`** and click **Next → Next → Install → Finish** (no Node.js, Python, or Admin password needed). Includes the System Tray Launcher, Dashboard UI, Phone/Browser Worker (`/worker.html`), release `mesh-agent.exe` + `mesh-coordinator.exe`, and clean uninstaller. See [installer/README.md](./installer/README.md).

## Low-Token Navigation Index (Read First!)
- **[`docs/MANUAL.md`](./docs/MANUAL.md)** — **Complete User, Connection, Admin & Debugging Manual** (everything a human needs!).
- **[`docs/GRAPH_INDEX.md`](./docs/GRAPH_INDEX.md)** — Deterministic Graphify-style module/symbol/API map (~80 lines).
- **[`docs/TASK_BOARD.md`](./docs/TASK_BOARD.md)** — GSD spec-driven status board for Phases 0–4.
- **[`docs/MATHEMATICAL_PROOFS.md`](./docs/MATHEMATICAL_PROOFS.md)** — Formal proofs of Theorems 1–8 (Halda partition, BLAKE3 ingress savings, Reed-Solomon durability, Amdahl + hedging, Ed25519 token security, kill-switch latency, DiLoCo convergence, device coverage).
- **[`docs/VERIFICATION_LOG.md`](./docs/VERIFICATION_LOG.md)** — Latest deterministic mathematical & Monte Carlo hypothesis test results.
- **[`docs/lab-admin-guide.md`](./docs/lab-admin-guide.md)** & **[`docs/security-model.md`](./docs/security-model.md)** — Campus IT permission sheet & threat model.
- **[`IMPLEMENTATION_PLAN.md`](./IMPLEMENTATION_PLAN.md)** — Original master roadmap.

## Quick Start (All Devices!)

```powershell
# 1. Start coordinator (handles 200+ mixed devices, E2EE WSS relay, BLAKE3 blobs, sccache, DiLoCo)
cargo run -p mesh-coordinator -- --listen 127.0.0.1:9000 --db meshpool.db

# 2. Start desktop/laptop agent (exposes OpenAI-compatible http://localhost:8080/v1)
cargo run -p mesh-agent -- run --coordinator http://127.0.0.1:9000 --pool local-pool --allow-active-desktop

# 3. Start dashboard UI + zero-install Phone/Browser worker (http://localhost:5173/worker.html)
cd apps/desktop
npm install
npm run dev
```

### Extra Verified CLI Tools (`mesh-agent`)
- `mesh-agent profile` — `<1s` hardware profiler + Tier 0–3 classifier
- `mesh-agent vault-put --coordinator ... --pool ... --file secret.txt` — Client-side `AES-256-GCM` + `Reed-Solomon 3-of-5` encrypted upload
- `mesh-agent vault-get --coordinator ... --pool ... --object-id <id> --key-hex <key> --out recovered.txt`
- `mesh-agent export-audit --coordinator ... --pool ... --format csv`

## Verification Suite
```powershell
python scripts/build_graph_index.py          # Regenerate docs/GRAPH_INDEX.md + docs/graph.json
python scripts/verify_proofs_hypothesis.py   # Verify Theorems 1..7 + Monte Carlo tests
cargo test --workspace                       # 18 Rust unit/integration/200-node/FFmpeg/E2EE tests
cd apps/desktop && npm run build             # TypeScript + Vite + worker.html production bundle
```

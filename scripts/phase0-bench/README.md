# Phase 0 — Reality Check Benchmark

Before trusting theoretical estimates across multiple laptops or a lab LAN, run these two scripts to measure:
1. Real **RTT**, **packet loss**, and **upload/download Mbps** between nodes (`bench_network.py`).
2. Real **`llama.cpp` RPC** inference performance (`tok/s`, TTFT, memory footprint, lid-close drop behavior) for **`Qwen4-35B-A3B` (`Q4_K_M`, ~24–25 GB)** (`bench_llama_rpc.py`).

Results are saved as JSON so they can directly calibrate `mesh-scheduler`'s Halda-style layer split weights.

---

## 1. Network Matrix Benchmark (`bench_network.py`)

Requires only Python 3.10+ (zero external dependencies).

### On each remote laptop / lab PC (listener):
```bash
python bench_network.py --serve --port 49150
```

### On your coordinator laptop (client):
```bash
# Same-machine loopback sanity check:
python bench_network.py --self-test

# Across 3 laptops (direct LAN or Tailscale IPs):
python bench_network.py --peers 100.64.0.2:49150,100.64.0.3:49150 --zone lab-cs1 --out results-net.json
```

Measures:
- TCP connect + ping-pong RTT (`min`, `avg`, `p50`, `p95`, `max` ms)
- Upload throughput (Mbps, sending `16 MiB` default)
- Download throughput (Mbps, receiving `16 MiB` default)
- Ping success rate / effective packet loss %

---

## 2. `llama.cpp` RPC Benchmark (`bench_llama_rpc.py`)

### On worker laptops (remember: bind to `127.0.0.1` or private Tailscale interface only — never `0.0.0.0` on public Wi-Fi!):
```bash
rpc-server --host 127.0.0.1 --port 50052
```

### On coordinator laptop:
```bash
python bench_llama_rpc.py \
  --model ./models/Qwen4-35B-A3B-Q4_K_M.gguf \
  --rpc 100.64.0.2:50052,100.64.0.3:50052 \
  --llama-server ./bin/llama-server \
  --out results-llm.json
```

If `--llama-server` or `--model` is not yet installed on a node, run with `--dry-run` to print the exact command and verify endpoint reachability.

---

## Pass Criteria (from `IMPLEMENTATION_PLAN.md`)
- Baseline RTT matrix recorded for LAN (~0.3–2 ms) and WAN (~20–80 ms).
- Baseline upload/download Mbps recorded per peer.
- `Qwen4-35B-A3B` `tok/s`, TTFT, and RAM/VRAM usage recorded across 3 laptops.
- Behavior observed when 1 laptop closes its lid mid-generation.

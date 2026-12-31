#!/usr/bin/env python3
"""MeshPool Phase 0 llama.cpp RPC inference benchmark helper.

Checks RPC peer reachability, builds the safe llama-server command, and measures
TTFT (time to first token), generation tok/s, and total latency via the
OpenAI-compatible /v1/chat/completions endpoint.
"""

from __future__ import annotations

import argparse
import json
import socket
import subprocess
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from typing import Any


def check_rpc_endpoint(endpoint: str, timeout: float = 3.0) -> dict[str, Any]:
    host, port_s = endpoint.rsplit(":", 1)
    port = int(port_s)
    t0 = time.perf_counter()
    try:
        with socket.create_connection((host, port), timeout=timeout):
            pass
        return {
            "endpoint": endpoint,
            "reachable": True,
            "connect_ms": round((time.perf_counter() - t0) * 1000.0, 2),
        }
    except OSError as exc:
        return {"endpoint": endpoint, "reachable": False, "error": str(exc)}


def wait_for_server(url: str, timeout_s: float = 120.0) -> bool:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(f"{url}/health", timeout=2.0) as resp:
                if resp.status == 200:
                    return True
        except Exception:
            time.sleep(0.5)
    return False


def run_completion_bench(base_url: str, prompt: str, max_tokens: int) -> dict[str, Any]:
    payload = json.dumps(
        {
            "model": "local",
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": max_tokens,
            "temperature": 0.2,
            "stream": True,
        }
    ).encode("utf-8")
    req = urllib.request.Request(
        f"{base_url}/v1/chat/completions",
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    t0 = time.perf_counter()
    ttft_ms: float | None = None
    chunks = 0
    text_parts: list[str] = []
    with urllib.request.urlopen(req, timeout=300.0) as resp:
        for raw_line in resp:
            line = raw_line.decode("utf-8", errors="replace").strip()
            if not line.startswith("data:"):
                continue
            data = line[5:].strip()
            if data == "[DONE]":
                break
            try:
                obj = json.loads(data)
            except json.JSONDecodeError:
                continue
            delta = (
                obj.get("choices", [{}])[0]
                .get("delta", {})
                .get("content", "")
            )
            if delta:
                if ttft_ms is None:
                    ttft_ms = (time.perf_counter() - t0) * 1000.0
                chunks += 1
                text_parts.append(delta)

    total_s = max(time.perf_counter() - t0, 1e-9)
    decode_s = max(total_s - ((ttft_ms or 0.0) / 1000.0), 1e-9)
    return {
        "ttft_ms": round(ttft_ms or 0.0, 2),
        "total_s": round(total_s, 3),
        "stream_chunks": chunks,
        "approx_tok_per_s": round(chunks / decode_s, 2) if chunks > 1 else 0.0,
        "output_preview": "".join(text_parts)[:240],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="MeshPool Phase 0 llama.cpp RPC Benchmark")
    parser.add_argument("--llama-server", default="llama-server", help="Path to llama-server binary")
    parser.add_argument("--model", required=True, help="Path to GGUF model (e.g., Qwen4-35B-A3B-Q4_K_M.gguf)")
    parser.add_argument("--rpc", default="", help="Comma-separated rpc-server endpoints (host:port)")
    parser.add_argument("--host", default="127.0.0.1", help="Bind host for llama-server (default: 127.0.0.1)")
    parser.add_argument("--port", type=int, default=8080, help="Port for llama-server")
    parser.add_argument("--ctx-size", type=int, default=8192, help="Context size")
    parser.add_argument("--n-gpu-layers", type=int, default=99, help="GPU layers to offload")
    parser.add_argument("--prompt", default="Write a concise Rust function that computes BLAKE3 chunk boundaries.")
    parser.add_argument("--max-tokens", type=int, default=128)
    parser.add_argument("--dry-run", action="store_true", help="Print command and check RPC endpoints only")
    parser.add_argument("--out", default="", help="Optional JSON report path")
    args = parser.parse_args()

    if args.host not in ("127.0.0.1", "localhost", "::1"):
        print(
            "[WARNING] Security invariant: llama-server should bind to 127.0.0.1 and be tunneled over E2EE."
        )

    rpc_endpoints = [e.strip() for e in args.rpc.split(",") if e.strip()]
    rpc_status = [check_rpc_endpoint(e) for e in rpc_endpoints]

    cmd = [
        args.llama_server,
        "-m", args.model,
        "--host", args.host,
        "--port", str(args.port),
        "-c", str(args.ctx_size),
        "-ngl", str(args.n_gpu_layers),
    ]
    if rpc_endpoints:
        cmd.extend(["--rpc", ",".join(rpc_endpoints)])

    report: dict[str, Any] = {
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "command": cmd,
        "rpc_endpoints": rpc_status,
        "benchmark": None,
    }

    print("[meshpool-bench] command:", " ".join(cmd))
    if args.dry_run:
        if args.out:
            with open(args.out, "w", encoding="utf-8") as fh:
                json.dump(report, fh, indent=2)
        return 0

    base_url = f"http://{args.host}:{args.port}"
    proc = subprocess.Popen(cmd)
    try:
        if not wait_for_server(base_url, timeout_s=180.0):
            raise RuntimeError("llama-server did not become healthy in 180s")
        report["benchmark"] = run_completion_bench(base_url, args.prompt, args.max_tokens)
        print(json.dumps(report["benchmark"], indent=2))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5.0)
        except subprocess.TimeoutExpired:
            proc.kill()

    if args.out:
        with open(args.out, "w", encoding="utf-8") as fh:
            json.dump(report, fh, indent=2)
        print(f"[meshpool-bench] wrote report to {args.out}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""MeshPool Phase 0 network RTT, throughput, and loss benchmark.

Zero external dependencies (Python 3.10+ stdlib).
Protocol (simple length-prefixed commands over TCP):
  b"PING"              -> echoes b"PONG"
  b"UP  " + 8B u64 len -> reads <len> bytes, replies b"OK  " + 8B elapsed_ns
  b"DOWN" + 8B u64 len -> streams <len> bytes of deterministic data
  b"QUIT"              -> closes connection
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import socket
import statistics
import struct
import threading
import time
from datetime import datetime, timezone
from typing import Any

PAYLOAD_BLOCK = b"M" * (64 * 1024)


def recv_exact(sock: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(min(n - len(buf), 256 * 1024))
        if not chunk:
            raise ConnectionError("unexpected EOF")
        buf.extend(chunk)
    return bytes(buf)


def handle_client(conn: socket.socket) -> None:
    try:
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        conn.settimeout(30.0)
        while True:
            try:
                cmd = recv_exact(conn, 4)
            except ConnectionError:
                break
            if cmd == b"PING":
                conn.sendall(b"PONG")
            elif cmd == b"UP  ":
                (total,) = struct.unpack(">Q", recv_exact(conn, 8))
                t0 = time.perf_counter_ns()
                remaining = total
                while remaining > 0:
                    chunk = conn.recv(min(remaining, 256 * 1024))
                    if not chunk:
                        return
                    remaining -= len(chunk)
                elapsed_ns = time.perf_counter_ns() - t0
                conn.sendall(b"OK  " + struct.pack(">Q", elapsed_ns))
            elif cmd == b"DOWN":
                (total,) = struct.unpack(">Q", recv_exact(conn, 8))
                remaining = total
                while remaining > 0:
                    to_send = PAYLOAD_BLOCK if remaining >= len(PAYLOAD_BLOCK) else PAYLOAD_BLOCK[:remaining]
                    conn.sendall(to_send)
                    remaining -= len(to_send)
            elif cmd == b"QUIT":
                break
            else:
                break
    except OSError:
        pass
    finally:
        conn.close()


def run_server(host: str, port: int, stop_event: threading.Event | None = None) -> None:
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((host, port))
    srv.listen(32)
    srv.settimeout(0.5)
    print(f"[meshpool-bench] listening on {host}:{port}")
    try:
        while stop_event is None or not stop_event.is_set():
            try:
                conn, _addr = srv.accept()
            except socket.timeout:
                continue
            t = threading.Thread(target=handle_client, args=(conn,), daemon=True)
            t.start()
    except KeyboardInterrupt:
        print("\n[meshpool-bench] server stopping")
    finally:
        srv.close()


def percentile(values: list[float], p: float) -> float:
    if not values:
        return 0.0
    sorted_vals = sorted(values)
    k = (len(sorted_vals) - 1) * p
    f = int(k)
    c = min(f + 1, len(sorted_vals) - 1)
    return sorted_vals[f] + (sorted_vals[c] - sorted_vals[f]) * (k - f)


def bench_peer(peer: str, pings: int, transfer_mb: int, timeout_s: float) -> dict[str, Any]:
    host, port_s = peer.rsplit(":", 1)
    port = int(port_s)
    total_bytes = transfer_mb * 1024 * 1024
    result: dict[str, Any] = {
        "peer": peer,
        "reachable": False,
        "connect_ms": None,
        "rtt_ms": None,
        "loss_pct": 100.0,
        "upload_mbps": 0.0,
        "download_mbps": 0.0,
        "error": None,
    }
    try:
        t0 = time.perf_counter()
        conn = socket.create_connection((host, port), timeout=timeout_s)
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        conn.settimeout(timeout_s)
        result["connect_ms"] = round((time.perf_counter() - t0) * 1000.0, 3)
        result["reachable"] = True

        rtts: list[float] = []
        failed = 0
        for _ in range(pings):
            try:
                p0 = time.perf_counter()
                conn.sendall(b"PING")
                resp = recv_exact(conn, 4)
                if resp == b"PONG":
                    rtts.append((time.perf_counter() - p0) * 1000.0)
                else:
                    failed += 1
            except OSError:
                failed += 1

        if rtts:
            result["rtt_ms"] = {
                "min": round(min(rtts), 3),
                "avg": round(statistics.mean(rtts), 3),
                "p50": round(percentile(rtts, 0.50), 3),
                "p95": round(percentile(rtts, 0.95), 3),
                "max": round(max(rtts), 3),
            }
        result["loss_pct"] = round((failed / max(pings, 1)) * 100.0, 2)

        # Upload test
        conn.sendall(b"UP  " + struct.pack(">Q", total_bytes))
        u0 = time.perf_counter()
        remaining = total_bytes
        while remaining > 0:
            to_send = PAYLOAD_BLOCK if remaining >= len(PAYLOAD_BLOCK) else PAYLOAD_BLOCK[:remaining]
            conn.sendall(to_send)
            remaining -= len(to_send)
        ack = recv_exact(conn, 12)
        u_elapsed = max(time.perf_counter() - u0, 1e-9)
        if ack[:4] == b"OK  ":
            result["upload_mbps"] = round((total_bytes * 8.0) / (u_elapsed * 1_000_000.0), 2)

        # Download test
        conn.sendall(b"DOWN" + struct.pack(">Q", total_bytes))
        d0 = time.perf_counter()
        remaining = total_bytes
        while remaining > 0:
            chunk = conn.recv(min(remaining, 256 * 1024))
            if not chunk:
                raise ConnectionError("EOF during download")
            remaining -= len(chunk)
        d_elapsed = max(time.perf_counter() - d0, 1e-9)
        result["download_mbps"] = round((total_bytes * 8.0) / (d_elapsed * 1_000_000.0), 2)

        conn.sendall(b"QUIT")
        conn.close()
    except Exception as exc:
        result["error"] = str(exc)
    return result


def print_table(results: list[dict[str, Any]]) -> None:
    print("\n| Peer | Reachable | Avg RTT (ms) | p95 RTT (ms) | Loss % | Upload (Mbps) | Download (Mbps) |")
    print("| :--- | :---: | :---: | :---: | :---: | :---: | :---: |")
    for r in results:
        if r["reachable"] and r["rtt_ms"]:
            print(
                f"| {r['peer']} | yes | {r['rtt_ms']['avg']:.2f} | {r['rtt_ms']['p95']:.2f} "
                f"| {r['loss_pct']:.1f}% | {r['upload_mbps']:.1f} | {r['download_mbps']:.1f} |"
            )
        else:
            print(f"| {r['peer']} | no | - | - | 100.0% | - | - | ({r['error']}) |")


def main() -> int:
    parser = argparse.ArgumentParser(description="MeshPool Phase 0 Network Benchmark")
    parser.add_argument("--serve", action="store_true", help="Run benchmark listener server")
    parser.add_argument("--host", default="127.0.0.1", help="Bind host for --serve (default: 127.0.0.1)")
    parser.add_argument("--port", type=int, default=49150, help="Port for --serve (default: 49150)")
    parser.add_argument("--peers", default="", help="Comma-separated host:port peers to measure")
    parser.add_argument("--self-test", action="store_true", help="Run loopback self-test")
    parser.add_argument("--pings", type=int, default=20, help="Number of ping samples per peer")
    parser.add_argument("--transfer-mb", type=int, default=16, help="MiB per upload/download test")
    parser.add_argument("--timeout", type=float, default=10.0, help="Socket timeout seconds")
    parser.add_argument("--zone", default="local", help="Zone label saved to JSON output")
    parser.add_argument("--out", default="", help="Optional path to write JSON report")
    args = parser.parse_args()

    if args.serve:
        run_server(args.host, args.port)
        return 0

    stop_event = None
    if args.self_test:
        stop_event = threading.Event()
        srv_thread = threading.Thread(
            target=run_server, args=("127.0.0.1", args.port, stop_event), daemon=True
        )
        srv_thread.start()
        time.sleep(0.15)
        peer_list = [f"127.0.0.1:{args.port}"]
    else:
        peer_list = [p.strip() for p in args.peers.split(",") if p.strip()]
        if not peer_list:
            parser.error("Provide --serve, --self-test, or --peers host:port,...")

    results = [bench_peer(p, args.pings, args.transfer_mb, args.timeout) for p in peer_list]
    if stop_event is not None:
        stop_event.set()

    report = {
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "zone": args.zone,
        "host": platform.node(),
        "os": f"{platform.system()} {platform.release()}",
        "cpu_count": os.cpu_count(),
        "pings": args.pings,
        "transfer_mb": args.transfer_mb,
        "results": results,
    }
    print_table(results)

    if args.out:
        with open(args.out, "w", encoding="utf-8") as fh:
            json.dump(report, fh, indent=2)
        print(f"\n[meshpool-bench] wrote report to {args.out}")

    return 0 if all(r["reachable"] for r in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())

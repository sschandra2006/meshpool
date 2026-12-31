# MeshPool — Lab Administrator Permission & Governance Guide

> **Policy Requirement:** MeshPool must **never** be installed on college, university, or corporate lab PCs without **explicit written permission** from the responsible lab administrator or IT department.

This document summarizes what MeshPool does, what it never does, how Lab Admin Mode keeps campus machines safe and undisturbed, and includes a sign-off block for written approval.

---

## 1. Executive Summary

MeshPool is an opt-in, owner-controlled distributed compute tool for academic projects (local open-weight AI inference, 3D Blender rendering, FFmpeg video transcoding, and content-addressed dataset/model caching).

When installed on approved lab machines in **Lab Admin Mode**, MeshPool:
- Runs **strictly during approved off-hours** (default: `21:00–07:00` local time) and **only when idle** (no active mouse/keyboard user session).
- Opens **zero inbound firewall ports** (all traffic is outbound-only TLS/QUIC or WebSocket on port `443`).
- Runs **only explicitly allowlisted, typed runners** (`llm_serve`, `ffmpeg`, `blender`, `wasm`, `vault`) — **no arbitrary shell execution**.
- Provides a **one-click global pause / kill switch** and per-machine local tray override that halts active tasks in under `1 second`.
- Logs **every task** (who submitted it, which runner ran, start/stop time, peak RAM/CPU/GPU, bytes transferred, termination reason) to an exportable audit log.

---

## 2. Security & Network Posture

| Property | Guarantee |
| :--- | :--- |
| **Inbound ports required** | **None (0)** — outbound-only HTTPS/WSS (TCP `443`) and optional LAN mDNS / QUIC. |
| **Encryption** | End-to-end encrypted (`Ed25519` node identity + `AEAD` tunnel frames). The signaling/relay server never sees plaintext payloads. |
| **RPC binding** | Internal engines (e.g., `llama.cpp` `rpc-server`) bind strictly to `127.0.0.1` (loopback only). |
| **Privilege level** | Standard non-admin user process; no kernel drivers, no VPN adapters, no registry tampering. |
| **Execution sandbox** | Allowlisted typed runners only. Arbitrary shell commands are rejected. `Wasmtime` capability sandbox for general CPU tasks. |
| **Authorization** | Every node requires explicit pool owner approval; every task requires a short-lived `Ed25519`-signed capability token. |
| **Revocation** | Lab Admin can revoke any single node or pause the entire lab zone immediately. |
| **Data privacy** | Vault shards are encrypted client-side (`AES-256-GCM`) before leaving the owner's device. |

---

## 3. Default Lab Admin Mode Guardrails

| Guardrail | Default Value | Configurable? |
| :--- | :--- | :--- |
| **Schedule window (quiet hours)** | `21:00–07:00` Mon–Sun | Yes (cron / hour range) |
| **Idle-only execution** | Enabled (no local input for ≥ 5 min) | Yes |
| **AC power only** | Enabled | Yes |
| **Minimum battery floor** | `40%` (for laptops) | Yes |
| **Max CPU utilization** | `60%` | Yes |
| **Max GPU utilization** | `80%` | Yes |
| **Max temperature cap** | `78 °C` | Yes |
| **Max upload bandwidth** | `20 Mbps` (WAN) | Yes |
| **Local SSD cache quota** | `20 GB` (LRU evicted) | Yes |
| **Global kill switch** | Available in Lab Admin Dashboard & CLI | Instant (`<1s` preemption) |

**Owner-Always-Wins Rule:** Local guardrails on any PC cannot be overridden remotely by any pool owner or coordinator.

---

## 4. Campus Bandwidth & Storage Protection

- **One Download per Lab Zone:** Large model weights and datasets (25–300 GB) are downloaded from the internet **once** into a designated LAN seed node, indexed by **BLAKE3** content hashes. Sibling lab PCs fetch chunks strictly over the local **1 Gbps LAN**, preventing campus ISP saturation.
- **No Persistent User Data Leakage:** Cached chunks are strictly bounded by the configured SSD quota (`LRU` eviction). Uninstalling removes the agent binary and cache directory cleanly.

---

## 5. Power & Thermal Estimates (Lab Planning)

| Tier | Typical Lab PC | Idle Draw | Active MeshPool Cap | Est. Overnight Window (`10h`) |
| :--- | :--- | :---: | :---: | :---: |
| Tier 0 | Office CPU / 8 GB RAM | ~25 W | ~45–60 W | ~0.25–0.35 kWh incremental |
| Tier 1 | iGPU / 16 GB RAM | ~30 W | ~65–85 W | ~0.35–0.55 kWh incremental |
| Tier 2 | Workstation w/ dGPU | ~45 W | ~160–250 W | ~1.15–2.05 kWh incremental |

---

## 6. Clean Uninstall Procedure

1. Pause/revoke the node from the **Nodes & Admin** tab (or press **Kill Switch** locally).
2. Stop the `mesh-agent` process / quit the tray app.
3. Delete the application binary and local cache directory (`~/.meshpool` or `%LOCALAPPDATA%\MeshPool`).
4. No residual drivers, firewall rules, or open ports remain.

---

## 7. Written Approval Sign-Off

| Field | Details |
| :--- | :--- |
| **Institution / Department** | |
| **Lab Room / Zone ID** | (e.g., `lab-cs1`) |
| **Authorized Machine Count** | |
| **Approved Schedule Window** | (e.g., `21:00–07:00`, weekends) |
| **Approved Runners** | `[ ] llm_serve  [ ] ffmpeg  [ ] blender  [ ] wasm  [ ] vault` |
| **Project Owner / Student Lead** | |
| **Contact Email / Phone** | |
| **Lab Admin / IT Approver Name** | |
| **Approver Signature & Date** | |
| **Approval Expiry / Review Date** | |

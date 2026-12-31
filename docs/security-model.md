# MeshPool — Security Model & Threat Analysis

> This document defines MeshPool's trust boundaries, cryptographic identity model, capability token design, and non-negotiable security invariants.

---

## 1. Non-Negotiable Invariants

1. **Owner Always Wins:** Local guardrails (AC-only, battery floor, idle-only, CPU/GPU/temp caps, quiet hours, snooze, and kill switch) always preempt remote jobs immediately (`<1s`). No remote message or pool role can bypass them.
2. **Never Expose Raw RPC Ports:** `llama.cpp` `rpc-server` and any internal worker endpoint must bind strictly to `127.0.0.1`. Cross-machine traffic flows exclusively through authenticated end-to-end encrypted MeshPool tunnels.
3. **Explicit Typed Runners Only:** Arbitrary shell execution is disabled by default. Agents only execute signed, allowlisted typed runners (`llm_serve`, `ffmpeg`, `blender`, `wasm`, `vault`). Optional `docker` jobs require explicit local owner opt-in.
4. **Short-Lived Capability Tokens:** Every `TaskLease` carries an `Ed25519`-signed capability token scoped to a single `job_id`, `task_id`, `node_id`, `runner`, expiration timestamp (`expires_at`), and resource ceilings.
5. **Client-Side Encryption for Private Vault:** Data stored in the shared vault is encrypted with `AES-256-GCM` and erasure-coded (`Reed-Solomon k-of-n`) on the owner's device **before** leaving it. Peers only store opaque ciphertext shards.
6. **Complete Auditability & Clean Revocation:** Every node records an append-only local JSONL audit log of executed tasks, resource usage, and control actions. Revoking a node blocks further heartbeats, leases, and relay frames immediately.

---

## 2. Trust Boundaries & Components

- **Trusted:** The local host OS and its owner; the owner's `Ed25519` private key.
- **Semi-Trusted (Control Plane):** `mesh-coordinator` handles pool metadata, join approvals, scheduling leases, and opaque WebSocket relay forwarding. It **cannot** decrypt vault chunks, forge owner capability tokens, or execute arbitrary commands on nodes.
- **Least-Privilege (Peer Nodes):** Peer nodes may be friends' laptops or approved lab PCs. They receive only scoped task leases, verified BLAKE3 content chunks, and (for vaults) encrypted erasure shards.

---

## 3. Identity & Authentication

- Each node generates an **`Ed25519` keypair** on first launch; its `NodeId` is the hex-encoded public key.
- **Join Flow:**
  1. Owner creates a pool and generates a short-lived invite code (`PoolInvite`).
  2. Joining node submits a `JoinRequest` containing its `NodeCard` (capabilities, guardrails, zone) signed by its `Ed25519` key.
  3. Owner explicitly approves the request and assigns a role: `owner`, `friend`, `contributor`, or `lab`.
- **Capability Tokens:**
  - Issued when a node claims a queued task lease.
  - Bound to `{ task_id, job_id, pool_id, node_id, runner, issued_at, expires_at, max_cpu_pct, max_ram_mb, max_runtime_s }`.
  - Verified by the receiving `mesh-agent` before spawning any runner process. Expired, mismatched, or tampered tokens are rejected and logged.

---

## 4. Transport Security Ladder

1. **LAN Direct (`mDNS` + TCP/QUIC):** Lowest latency (~0.3 ms) inside a lab or home zone. Encrypted session envelope using authenticated key exchange.
2. **WAN Direct (`Iroh` QUIC / UDP Hole Punching):** TLS 1.3 + `Ed25519` peer identity for friend-to-friend connections.
3. **Outbound-Only Port-443 WSS Relay Fallback:** Survives strict campus proxies, CGNAT, and symmetric NATs without opening any inbound ports. Only opaque ciphertext frames traverse the relay.

---

## 5. Threat Matrix & Mitigations

| Threat | Mitigation |
| :--- | :--- |
| Compromised coordinator attempts arbitrary RCE | Typed runner allowlist + owner-signed capability tokens; no shell runner exists. |
| Unauthorized peer probes `ggml-rpc` on LAN | `rpc-server` binds strictly to `127.0.0.1`; only encrypted tunnel bridges loopback sockets. |
| Relay operator reads private data/prompts | End-to-end encryption on tunnels; client-side `AES-256-GCM` on vault shards. |
| Malicious peer returns corrupted model chunks | Every chunk is addressed and verified by its **BLAKE3** cryptographic hash on receipt. |
| Stolen/expired task token replayed on another node | Tokens bind to `node_id`, `task_id`, and short `expires_at` window. |
| Rogue or noisy job drains friend's laptop | `mesh-guard` preempts in `<1s` on battery, AC unplug, temp spike, input activity, or kill switch. |
| Lost/offline laptop holds unique backup data | `Reed-Solomon` `k-of-n` erasure coding reconstructs vault objects from any `k` surviving shards. |
| Departed student/friend remains in pool | Owner revokes `node_id` in coordinator; heartbeats, claims, and relay routes are rejected immediately. |

---

## 6. Future Hardening (Phase 3–4)

- Hardware/OS code signing (Windows Authenticode, macOS notarization) to eliminate SmartScreen/Gatekeeper warnings.
- `TOPLOC`-style activation verification for untrusted inference contributors.
- Automated `Wasmtime` fuel & memory metering limits per capability token.
- Signed reproducible release artifacts + SBOM generation.

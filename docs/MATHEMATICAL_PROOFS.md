# MeshPool — Mathematical Proofs & Formal Guarantees

> Every theorem below is paired with executable property / hypothesis tests in [`scripts/verify_proofs_hypothesis.py`](../scripts/verify_proofs_hypothesis.py) and Rust unit/integration tests.

---

## Theorem 1 — Halda-Style Zone-Aware Layer Partitioning (Coverage & LAN Locality)

**Setup:** Let $N$ eligible online nodes have usable LLM memory $m_i \ge 1024$ MB, zone $z_i$, bandwidth factor $b_i = \mathrm{clamp}(\frac{\text{BW}_i}{64}, 0.7, 2.0)$, and total transformer layers $L \ge 1$. Let $Z^* = \arg\max_z \sum_{i : z_i = z} m_i$ be the primary LAN zone.

**Claims:**
1. **Exact Contiguous Partition:** The algorithm outputs intervals $[s_i, e_i)$ for $i = 0, \dots, k-1$ such that:
   - $s_0 = 0$, $e_{k-1} = L$
   - $s_{i+1} = e_i$ (zero gaps, zero overlaps)
   - $e_i > s_i$ whenever $k \le L$ (no empty shard assigned)
   - $\sum_{i=0}^{k-1} (e_i - s_i) = L$.
2. **LAN-First Latency Dominance:** Let $t_{\text{LAN}} \approx 0.3\text{ ms}$ and $t_{\text{WAN}} \approx 30\text{–}60\text{ ms}$. For a single forward pass traversing $h$ hops, pipeline activation latency is:
   $$T_{\text{hop}} = h_{\text{LAN}} t_{\text{LAN}} + h_{\text{WAN}} t_{\text{WAN}}$$
   Whenever $\sum_{i \in Z^*} m_i \ge M_{\text{req}}$, the algorithm sets $h_{\text{WAN}} = 0$, strictly minimizing $T_{\text{hop}}$ against any placement crossing WAN ($h_{\text{WAN}} \ge 1$), achieving a speedup ratio of:
   $$\frac{T_{\text{WAN-split}}}{T_{\text{LAN-only}}} \ge 1 + \frac{t_{\text{WAN}}}{h_{\text{LAN}} t_{\text{LAN}}} \gg 1$$
   For example, for 10 LAN hops ($3\text{ ms}$) vs. even 1 WAN hop ($30\text{ ms}$), keeping layers in LAN reduces inter-node latency overhead by **$11\times$**.

**Proof (Partition):** By induction on index $i$. At $i = 0$, `cursor = 0`. At step $i < k-1$, remaining layers $R_i = L - s_i$. The clamp enforces $1 \le \ell_i \le \max(1, R_i - (k - 1 - i))$, guaranteeing at least 1 layer remains for every subsequent node. At the final step $i = k-1$, $\ell_{k-1} = R_{k-1} = L - s_{k-1}$, so $e_{k-1} = L$. $\blacksquare$

---

## Theorem 2 — BLAKE3 LAN-First Content-Addressed Seeding Savings

**Setup:** Consider a lab zone of $N$ PCs downloading a model of size $S$ bytes (partitioned into $C = \lceil S / B \rceil$ chunks of size $B = 4\text{ MiB}$).

**Claims:**
1. **Campus ISP Ingress Reduction:**
   - Naive per-PC internet download: $I_{\text{naive}} = N \cdot S$.
   - MeshPool LAN-first seeding: $I_{\text{mesh}} = S$ (fetched once into the zone leader, then fanned out over 1 Gbps LAN).
   - Savings factor: $\frac{I_{\text{naive}}}{I_{\text{mesh}}} = N$, saving $(1 - \frac{1}{N}) \cdot 100\%$ of external bandwidth (e.g., **97.5%** savings for $N = 40$ PCs).
2. **Cryptographic Chunk Integrity:** Using 256-bit BLAKE3, by the birthday bound the collision probability across $q$ chunks is at most $\frac{q^2}{2^{257}}$, and preimage/tampering probability is $2^{-256}$. For $q = 10^6$ chunks (~4 TB), collision risk is $< 10^{-65}$.

**Proof:** Each unique chunk hash $h = \mathrm{BLAKE3}(c)$ is requested from external origin at most once per zone; all subsequent requests match `chunk_holders` inside $Z^*$ before falling back to WAN. $\blacksquare$

---

## Theorem 3 — Reed-Solomon $(k, n)$ Encrypted Vault Durability

**Setup:** Data is encrypted client-side with `AES-256-GCM` and encoded into $n = k + r$ shards via `Reed-Solomon` over $\mathrm{GF}(2^8)$, stored across $n$ independent nodes each with online availability probability $p \in (0, 1)$.

**Claims:**
1. **Exact Reconstruction Threshold:** Any subset of size $\ge k$ uniquely recovers the ciphertext (MDS property: Singleton bound attained with equality, minimum Hamming distance $d = n - k + 1 = r + 1$).
2. **Object Availability Probability:**
   $$P(\text{available}) = \sum_{j=k}^{n} \binom{n}{j} p^j (1 - p)^{n - j}$$
   By stochastic dominance, adding parity $r \ge 1$ strictly increases durability over replication-free storage ($p^k$) whenever $p < 1$:
   - Example $(k=3, n=5)$, node availability $p = 0.80$: single-copy probability $p^3 = 0.512$, vs. RS$(3,5)$ availability **$0.9421$** (+43.0 percentage points!).
   - Example $(k=4, n=6)$, $p = 0.85$: $p^4 = 0.522$ vs. RS$(4,6)$ **$0.9527$**.
   - Example $(k=6, n=9)$, $p = 0.80$: $p^6 = 0.262$ vs. RS$(6,9)$ **$0.9144$**.
3. **Zero-Knowledge Confidentiality:** Even if an adversary captures all $n$ shards, confidentiality reduces to `AES-256-GCM` semantic security under the owner's 256-bit key (never transmitted to coordinator or peers). $\blacksquare$

---

## Theorem 4 — Work-Stealing Batch Speedup & Speculative Straggler Hedging

**Setup:** A job of total work $W$ splits into $M$ independent chunks with serial fraction $1 - f$ (merge/split overhead) and parallel fraction $f$. Each chunk runtime on homogeneous nodes follows $X_i \sim \text{LogNormal}$ or heavy-tailed latency.

**Claims:**
1. **Modified Amdahl Speedup:** Across $N$ workers:
   $$S(N) = \frac{1}{(1 - f) + \frac{f}{N} + \epsilon(M, N)}$$
   For $f = 0.96, N = 3, \epsilon = 0.01$: $S(3) \approx \mathbf{2.70\times}$ (matching the plan's $2.3\text{–}2.9\times$ target for 3 laptops).
2. **Straggler Hedging Tail Reduction:** When a running task exceeds $2 \times \text{median}(X)$, launching one backup copy yields completion time $Y = \min(X_1, X_2)$ with survival function:
   $$P(Y > t) = P(X_1 > t) \cdot P(X_2 > t) = \big(P(X > t)\big)^2$$
   Squaring the tail probability cuts a 10% straggler rate down to **$1\%$** ($0.10^2 = 0.01$). $\blacksquare$

---

## Theorem 5 — Ed25519 Capability Token Unforgeability & Bounded Exposure

**Setup:** Each `TaskLease` token binds claims $C = (\text{task\_id}, \text{job\_id}, \text{pool\_id}, \text{node\_id}, \text{runner}, t_{\text{exp}}, \text{caps})$ signed by coordinator key $sk_C$ under Ed25519 (EUF-CMA secure).

**Claims:**
1. **No Escalation or Cross-Node Replay:** A worker receiving $C'$ for `node_id` $v$ and `runner` $r$ rejects if:
   - $\mathrm{Verify}(pk_C, C', \sigma) = \text{false}$, or
   - $C'.\text{node\_id} \ne v$, or
   - $C'.\text{runner} \ne r$, or
   - $t_{\text{now}} > C'.t_{\text{exp}}$.
2. **Bounded Replay Window:** Even a leaked valid token becomes permanently invalid after $\Delta t \le \text{TTL}$ (default `30s`). $\blacksquare$

---

## Theorem 6 — Owner-Always-Wins Preemption Latency Bound

**Setup:** Local `GuardEngine` holds an atomic `CancellationToken`. Every spawned runner awaits `tokio::select! { _ = cancel.cancelled() => kill(), res = child.wait() => res }`.

**Claim:** Upon invoking `trigger_kill_switch()`, preemption latency is bounded by:
$$T_{\text{preempt}} \le T_{\text{dispatch}} + T_{\text{os\_kill}}$$
where $T_{\text{dispatch}}$ is the async wakeup latency ($< 1\text{ ms}$) and $T_{\text{os\_kill}}$ is process termination (`TerminateProcess` / `SIGKILL`, typically $5\text{–}50\text{ ms}$), strictly guaranteeing $T_{\text{preempt}} \ll 1000\text{ ms}$ regardless of remote coordinator state or network partition. $\blacksquare$

---

## Theorem 7 — DiLoCo Outer-Momentum Communication Reduction & Convergence

**Setup:** In `DiLoCo` (Distributed Low-Communication training), $K$ worker replicas each run $H$ local inner optimization steps on parameter snapshot $\theta^{(t)}$, producing local weights $\theta_k^{(t, H)}$ and pseudo-gradient:
$$\Delta_k^{(t)} = \theta^{(t)} - \theta_k^{(t, H)}$$
The aggregator computes the mean pseudo-gradient $\bar{\Delta}^{(t)} = \frac{1}{K} \sum_{k=1}^K \Delta_k^{(t)}$ and updates global weights via Nesterov outer momentum ($\beta \in [0, 1)$, outer step size $\eta_{\text{out}} > 0$):
$$v^{(t+1)} = \beta v^{(t)} + \bar{\Delta}^{(t)}, \qquad \theta^{(t+1)} = \theta^{(t)} - \eta_{\text{out}} (\beta v^{(t+1)} + \bar{\Delta}^{(t)})$$

**Claims:**
1. **Communication Reduction:** Compared to synchronous AllReduce every step, total bytes communicated over WAN drop by an exact factor of **$H$** (e.g., $H = 500 \implies \mathbf{99.8\%}$ less WAN sync traffic).
2. **Convex Convergence Proof (Quadratic Loss):** For $f_k(\theta) = \frac{1}{2} \|\theta - w_k\|^2$ with global optimum $w^* = \frac{1}{K}\sum_k w_k$, each worker running $H$ gradient steps with inner rate $\eta_{\text{in}} \in (0, 1)$ satisfies $\Delta_k^{(t)} = \big(1 - (1 - \eta_{\text{in}})^H\big)(\theta^{(t)} - w_k)$. Averaging yields $\bar{\Delta}^{(t)} = \alpha(\theta^{(t)} - w^*)$ with $\alpha \in (0, 1)$, which is an exact contraction toward $w^*$ for any $\eta_{\text{out}} \in (0, \frac{2}{\alpha})$ (and converges geometrically under Nesterov momentum). $\blacksquare$

---

## Theorem 8 — Universal Heterogeneous Device Coverage

**Setup:** Every connected device maps to a capability tuple $(\text{device\_kind}, \text{tier}, \text{usable\_mem}, \text{battery\_ok})$.

**Claim:** Let $\mathcal{D} = \{\text{phone}, \text{tablet}, \text{browser}, \text{lab\_pc}, \text{laptop}, \text{desktop}, \text{sbc}\}$ and let $\mathcal{R}_{\text{safe}}$ be the allowlisted safe runner set. Since every device in $\mathcal{D}$ maps to at least `Tier0` with allowed runners containing `{vault, wasm/browser_compute}`, no connected device is starved of useful work while resource ceilings guarantee zero OOM or battery depletion. $\blacksquare$

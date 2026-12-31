# MeshPool — Mathematical & Hypothesis Verification Log

> **Generated:** 2026-12-31T19:00:30.905400+00:00  
> **Seed:** `20270101` (deterministic, reproducible)

## Summary

| Theorem | Status | Key Verified Metric |
| :--- | :---: | :--- |
| Theorem 1: Halda Zone-Aware Layer Partition | **PASS** | 500 random topologies, 254 LAN-fit cases, 100.0% LAN locality |
| Theorem 2: BLAKE3 LAN-First Seeding Ingress Savings | **PASS** | 40 PCs -> 97.5% ingress saved; 200 PCs -> 99.5% saved |
| Theorem 3: Reed-Solomon k-of-n Vault Durability (Exact vs Monte Carlo) | **PASS** | RS(3,5) exact=0.9421 vs empirical=0.9426 (z=0.35) |
| Theorem 4: Work-Stealing Amdahl Speedup & Hedging Tail Bound | **PASS** | 3-laptop speedup=2.7x; p95 tail cut 4.05x |
| Theorem 7: DiLoCo Outer-Momentum Convergence & Bandwidth Reduction | **PASS** | dist 20.2044 -> 0.000703 (20x fewer WAN syncs) |

## Reed-Solomon Vault Durability Table (Exact vs. 20,000 Monte Carlo Draws)

| Config | Node p | No Parity (p^k) | Exact RS | Empirical | z-score |
| :--- | :---: | :---: | :---: | :---: | :---: |
| RS(3,5) | 0.8 | 0.512 | 0.9421 | 0.9426 | 0.35 |
| RS(4,6) | 0.85 | 0.522 | 0.9527 | 0.9556 | 1.92 |
| RS(6,9) | 0.8 | 0.2621 | 0.9144 | 0.9131 | 0.66 |
| RS(8,12) | 0.85 | 0.2725 | 0.9761 | 0.9756 | 0.44 |

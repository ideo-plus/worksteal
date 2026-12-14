# Specification-Side Lean 4 / Veil Verification Environment (`verification/lean-veil/`)

> Language: **English** | [日本語](README.ja.md)

This directory is an isolated Lean 4 (Veil) verification environment targeting the Quint formal specification ([verification/quint/worksteal.qnt](../quint/worksteal.qnt)) and its bounded verification module ([verification/quint/worksteal_bounded.qnt](../quint/worksteal_bounded.qnt)).

## 1. Strict Environment Separation Policy (Veil vs. Aeneas)

In accordance with Section 4 of [AGENTS.md](../../AGENTS.md) and Section 7 of [docs/spec/srs.md](../../docs/spec/srs.md), specification-side Lean (Veil) and implementation-side Lean (Aeneas: `verification/lean-aeneas/`) are completely isolated across four axes:

| Separation Axis | Specification-Side Lean (Veil) | Implementation-Side Lean (Aeneas) |
| --- | --- | --- |
| Directory | `verification/lean-veil/` | `verification/lean-aeneas/` |
| `lean-toolchain` | [lean-toolchain](lean-toolchain) (`leanprover/lean4:v4.35.0`) | Independently managed for the Aeneas requirement |
| `lakefile` | Independently managed Veil workspace | Independently managed for Charon / Aeneas extracted artifacts |
| CI Jobs | Operated independently as specification verification jobs | Operated independently as implementation proof jobs |

## 2. Veil Verification Reporting Convention

When reporting Veil verification results in documentation, PRs, or reports, strictly observe the following distinctions:

1. **`--backend veil` (`#model_check compiled`):** **Exhaustive state checking** that is **not verified by the Lean kernel**. Never describe it as a "Lean-verified proof."
2. **`--inductive-invariant`:** An **SMT-solver-trusted proof** (the SMT solver is part of the TCB).
3. **Lean-kernel-verified proof:** Only **`--proofs`** and **`#updr`** may be described as "Lean-kernel-verified proofs."
4. **Explicit target boundary:** Every Veil result verifies the **Quint specification itself (`.qnt` path, target commit SHA, and invariant name)** and must never be described as a proof of the Rust implementation.
5. **Reserved keyword avoidance:** To avoid reserved keyword collisions during Veil translation, none of the `.qnt` files under `verification/quint/` use the identifier `invariant`; they use `inv` and `*Inv` instead.

## 3. Tool Requirements, Execution Rules, and Measured Results

### 3.1 Tool Requirements and `heavy-queue` Execution Rules

- Required tools: `quint >= 0.35.0` (supporting `--backend veil`, `--inductive-invariant`, `--proofs`, and `--synthesize-invariant`) and Lean 4 (`v4.35.0`, managed by `elan`) matching [lean-toolchain](lean-toolchain).
- To respect the host-wide single concurrent Lean build limit (at most 1 concurrent build), always execute Veil translation and Lean 4 builds/checks through `heavy-queue`:
  ```sh
  heavy-queue run --kind lean -- quint verify --backend=veil --invariant=inv verification/quint/worksteal_bounded.qnt
  ```

### 3.2 Measured Results (`quint 0.35.0` / Lean `v4.35.0`)

- **Verification kind:** **Exhaustive state checking not verified by the Lean kernel** via `--backend veil` (`#model_check compiled`) (not a Lean-kernel-verified proof and not a proof of the Rust implementation).
- **Target:** Composite invariant `inv` (encompassing all 12 invariants) of [verification/quint/worksteal_bounded.qnt](../quint/worksteal_bounded.qnt).
- **Measured result:** `[Veil] Explored 58260880 states.` / `[ok] No violation found (222311ms)` (approx. 222.3 s; all 58,260,880 states exhaustively explored with 0 violations).
- **Future extensions:** `--inductive-invariant` (SMT-solver-trusted proof) and `--proofs` / `#updr` (Lean-kernel-verified proof) for unbounded domains will be added incrementally in this isolated environment once the specification is finalized.

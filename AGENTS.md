# `worksteal` Repository Conventions (`AGENTS.md`)

> Language: **English** | [日本語](AGENTS.ja.md)

This document defines the permanent engineering and operational conventions specific to `ideo-plus/worksteal`. Refer to the authoritative specification and design documents below for full details.

## Authoritative Documents

- Software Requirements Specification (SRS / EARS): [docs/spec/srs.md](docs/spec/srs.md)
- Acceptance Scenarios (Gherkin): [features/](features/)
- Domain Model, Crate Boundaries, and Formal Verification Design: [docs/design/domain-and-crates.md](docs/design/domain-and-crates.md)
- YAML Configuration Schema Specification: [docs/design/config-schema.md](docs/design/config-schema.md)
- Anti-Copyleft and License Compliance Policy: [docs/design/license-and-copyleft-policy.md](docs/design/license-and-copyleft-policy.md)
- Dependency License and Source Check Configuration: [deny.toml](deny.toml)
- Documentation and Specification Consistency Checker: [scripts/check_docs_consistency.py](scripts/check_docs_consistency.py)
- Unified Local Verification Script: [scripts/check_pr.sh](scripts/check_pr.sh)
- Independent AST Linter: `tools/syn-check` (pure judge: `tools/syn-check/judge`)

## 1. Project Overview and Forward Verification Pipeline

`worksteal` is a work-stealing task dispatcher and worker-pool coordinator running on the Orca multi-agent platform and GitHub Merge Queue. Development and verification follow this forward pipeline:

1. **Requirements and Acceptance Specifications**: Establish the SRS (EARS 5 patterns) and Gherkin scenarios as the primary source of truth.
2. **Formal Specification (clean-room Quint)**: Build and model-check concurrent state-transition models (`.qnt`) strictly from the SRS and Gherkin without reading the Rust implementation.
3. **Functional Core (`worksteal-domain`)**: Implement in pure Rust with no I/O, locks, interior mutability, `unsafe`, floating-point arithmetic, or string types, and prove 7 theorems in Lean 4 via Charon / Aeneas.
4. **Imperative Shell (`worksteal-runtime` / `worksteal-cli` / `worksteal-lint`)**: Verify through Quint ITF 1:1 model-based testing (MBT) replay, boundary property-based testing (PBT), and the `syn` AST linter.

## 2. Issue and PR Conventions

- **Japanese for Issues and PRs**: Write all Issue and PR titles, descriptions, headings, review comments, and replies in Japanese (keep code identifiers, commands, outputs, URLs, and direct quotes verbatim).
- **No PR without an Issue**: Link every PR to a tracked Issue (`Closes #<N>` / `Refs #<N>`).
- **Parent-Child Issues via Sub-issues API**: Register child issues under their parent issue using the GitHub Sub-issues API rather than relying solely on body links.
- **Zero Backward-Compatibility Code**: Because the project is pre-release, do not leave compatibility layers or fallback branches for superseded specs or transitional states.
- **No Temporary Artifacts in Git**: Do not commit migration notes, work logs, temporary review logs, or scratch files to the repository.
- **Run Deterministic Checks Before Pushing**: Verify `python3 scripts/check_docs_consistency.py` after documentation or spec edits, and verify `bash scripts/check_pr.sh` after Rust code, linter, or CI edits before pushing.
- **No `syn-check` Suppression Comments**: Never write `// syn-check: ...` or similar suppression comments under `crates/` (even a single occurrence fails `scripts/check_pr.sh` and the CI `syn-check` job). Resolve violations structurally.

## 3. Clean-Room Specification Isolation and Four Anti-Vacuity Conditions

- **Clean-Room Isolation**: Author Quint specifications under `verification/quint/` strictly from [docs/spec/srs.md](docs/spec/srs.md) and [features/](features/). Never reverse-engineer specifications from Rust code.
- **Four Anti-Vacuity Conditions**: Every Quint specification must satisfy all four conditions:
  1. Mutant specifications that intentionally violate invariants must trigger `[violation]` during model checking.
  2. Every defined action must be reachable, and Gherkin scenarios must be replayable via `quint test`.
  3. Maintain an explicit mapping table between Quint state variables/actions and `worksteal-domain` types/functions.
  4. Document the Apalache / TLC exploration bounds (step limits and finite constants) and the limitations outside those bounds.

## 4. Lean 4 Environment Separation and Zero Gates

- **Complete Environment Separation**: Keep specification-side Lean (Veil: `verification/lean-veil/`) and implementation-side Lean (Aeneas: `verification/lean-aeneas/`) completely isolated in directory, `lean-toolchain`, `lakefile`, and CI jobs (see Section 3 of [docs/design/domain-and-crates.md](docs/design/domain-and-crates.md)).
- **Five Zero-Gate Conditions**: Lean 4 proofs (`worksteal-domain` and `tools/syn-check/judge`) must pass all five checks with zero violations (`verification/lean-aeneas/scripts/verify.sh` and CI `Lean Verify Gate`):
  1. Extraction artifact drift against re-run Charon / Aeneas output = 0
  2. `lake build` warnings = 0
  3. Transitive references to uninterpreted axioms from extracted definitions outside `.Insts.` = 0
  4. `sorry` / `admit` = 0
  5. Axiom dependencies restricted solely to the three standard Lean axioms (`propext`, `Classical.choice`, `Quot.sound`)

## 5. Review Thread Resolution

- Branch protection on `main` enforces GitHub's "Require conversation resolution before merging"; PRs with unresolved review threads cannot merge.
- Follow the strict sequence: **fix -> verify -> push -> reply to the thread with evidence and resolution details -> resolve**.
- Never delete review bot comments to bypass conversation resolution requirements.

## 6. Secret Non-Exposure and Fail-First Behavior

- **Secret Non-Exposure**: Never output tokens, webhook shared secrets, SSH keys, or credentials in plaintext in the repository, configuration files, metrics, or logs. Configuration files may only reference environment variable names.
- **Fail-First**: Without silent defaults or suppression, immediately reject configuration violations (unknown keys, type mismatches, out-of-range values, duplicate definitions, forbidden model intersections), invalid inputs, and stale `FencingEpoch` tokens; and reject and unconditionally transition to `Escalated` upon destructive action requests (such as discarding unpushed local diffs), restricted-action requests (including non-destructive ones such as `DesignApproval` or `CiWorkflowChangeApproval`), or uninspectable worktree states.

## 7. Anti-Copyleft and License Compliance

- **No GPL-Family Copyleft or Unknown-Provenance Code**: Never introduce strong or weak copyleft licenses (such as GPL, AGPL, or LGPL) or code with unknown license or provenance.
- **Scope of Clean-Room Policy**: Applies not only to crate dependencies, but also to copied snippets, reference ports, generated code, and scripts.
- **Dependency Gate via `cargo-deny`**: Validate both the root workspace and `tools/syn-check` against the explicit permissive-only `allow` list (`all-features = true`) in [deny.toml](deny.toml), enforced by `scripts/check_pr.sh` and the standalone workflow [.github/workflows/cargo-deny.yml](.github/workflows/cargo-deny.yml) (triggered on dependency/`deny.toml` changes, weekly schedule, and manual dispatch, independent of `CI Gate`, `Lean Verify Gate`, and Merge Queue). Never add copyleft dependencies to `allow` without explicit approval. See [docs/design/license-and-copyleft-policy.md](docs/design/license-and-copyleft-policy.md) for details.

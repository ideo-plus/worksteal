# worksteal

> Language: **English** | [日本語](README.ja.md)

`worksteal` is a work-stealing task dispatcher and worker-pool coordinator built for the Orca multi-agent development platform and GitHub Merge Queue.

The repository implements the forward formal-verification pipeline across the Rust workspace (`crates/`), clean-room Quint specifications (`verification/quint/`), implementation-side Lean 4 proofs for `worksteal-domain` and `tools/syn-check/judge` (`verification/lean-aeneas/`), the isolated specification-side Veil environment (`verification/lean-veil/`, currently running Lean-kernel-unverified exhaustive state checks via `--backend veil` / `#model_check compiled`, with Lean-kernel-verified proofs planned as a future extension), and the independent `syn` AST linter (`tools/syn-check/`).

## Key Design Highlights

- **Multi-repository isolation and host resource protection**: Manages independent `RepoPool` instances per repository within a single daemon while enforcing host-wide resource limits (`kern.num_files`, concurrent Lean builds, and concurrent Apalache runs).
- **Two-tier queues and deterministic work stealing**: Combines a per-worker `LocalDeque` with a repository-shared four-tier priority queue (`MergeQueueRecovery` -> `StalePrRecovery` -> `BugFirst` -> `Normal`). Releases workers immediately upon Merge Queue admission and prioritizes recovery of ejected PRs and orphaned tasks from faulted workers.
- **Composite heartbeat and split-brain prevention**: Determines liveness and lease renewal by combining Orca worker status, active worktree processes, and `heavy-queue` execution, backed by monotonically increasing fencing tokens (`FencingEpoch`) and stale-worker interruption notices.
- **Non-destructive safety rails and Fail-First validation**: Supports `--dry-run`, immediate `pause`/`resume`, preservation of unpushed local diffs, unconditional escalation (`Escalated`) for five restricted-action categories, Fail-First startup validation of `worksteal.yaml`, and atomic configuration reloads.

## Forward Formal-Verification Pipeline

```text
SRS / EARS (docs/spec/srs.md)
  -> Gherkin acceptance scenarios (features/*.feature)
    -> clean-room Quint formal specification (Apalache / TLC / Veil -> Lean 4)
      -> Functional Core (worksteal-domain: pure Rust -> Charon / Aeneas -> 7 Lean 4 theorems)
      -> Imperative Shell (worksteal-runtime / worksteal-cli: ITF 1:1 MBT / boundary PBT / syn AST linter)
```

## Repository Layout

| Path | Role |
| --- | --- |
| [docs/spec/srs.md](docs/spec/srs.md) | Software Requirements Specification (ISO/IEC/IEEE 29148-2018 / EARS 5 patterns) |
| [features/](features/) | Gherkin acceptance scenarios (`@SC-*` / `@REQ-WS-*` bidirectional traceability) |
| [docs/design/domain-and-crates.md](docs/design/domain-and-crates.md) | Domain model, crate boundaries, 7 Lean 4 theorems, MBT/PBT, and AST linter design |
| [docs/design/config-schema.md](docs/design/config-schema.md) | `worksteal.yaml` schema specification, startup/reload error contract, and PBT classes |
| [docs/design/license-and-copyleft-policy.md](docs/design/license-and-copyleft-policy.md) | Anti-copyleft policy and `cargo-deny` dependency compliance guide |
| [crates/](crates/) | Rust workspace (`worksteal-domain` Functional Core, `worksteal-runtime` Imperative Shell, `worksteal-cli`) |
| [verification/quint/](verification/quint/) | Clean-room Quint specifications, acceptance tests, mutant specs, and ITF MBT corpora |
| [verification/lean-aeneas/](verification/lean-aeneas/) | Implementation-side Lean 4 proofs (Charon / Aeneas extraction and zero-gate verification) |
| [verification/lean-veil/](verification/lean-veil/) | Specification-side Lean 4 (Veil) isolated verification environment |
| [tools/syn-check/](tools/syn-check/) | Independent `syn` AST linter and formally verified pure judge (`tools/syn-check/judge`) |
| [deny.toml](deny.toml) | `cargo-deny 0.20.2` license allowlist, ban rules, and source restrictions |
| [scripts/check_docs_consistency.py](scripts/check_docs_consistency.py) | Deterministic documentation, spec, Gherkin, YAML, link, and bilingual consistency checker |
| [scripts/check_pr.sh](scripts/check_pr.sh) | Unified local verification script (docs, formatting, `cargo-deny`, clippy, tests, `syn-check`, `aislop`, Lean) |
| [.github/workflows/ci.yml](.github/workflows/ci.yml) | Main CI workflow (`pull_request` / `merge_group` / `push`, `CI Gate` and `Lean Verify Gate`) |
| [.github/workflows/cargo-deny.yml](.github/workflows/cargo-deny.yml) | Standalone `cargo-deny` license and dependency check workflow (dependency changes, weekly schedule, manual dispatch) |
| [AGENTS.md](AGENTS.md) | Repository-specific permanent engineering and review conventions |

## Installation

Prerequisites:

- Rust 1.89 or later (`edition = "2024"` and dependency MSRV)
- A C compiler (`cc` / `clang` / `gcc`) for building bundled SQLite via `rusqlite` (system `libsqlite3` is not required)

Install the `worksteal` binary directly from the Git repository with `cargo install`:

```sh
cargo install --locked --git https://github.com/ideo-plus/worksteal worksteal
```

Verify the installation:

```sh
worksteal --version
worksteal --help
```

`worksteal --version` prints the version and, for builds from a git checkout (including `cargo install --git` and `--path`), the 12-character commit it was built from, such as `worksteal 0.1.0 (d745c527ac2a)` (`-dirty` is appended when the checkout had uncommitted changes).

## Local Verification

Run the documentation consistency checker (requires Python 3 and PyYAML):

```sh
python3 -m pip install pyyaml
python3 -B scripts/check_docs_consistency.py
python3 -B -m unittest discover -s scripts/tests -t scripts
```

Run the full local PR gate (install Node dependencies with `npm ci` beforehand to run the `aislop` gate locally; without `node_modules/aislop`, `scripts/check_pr.sh` skips the `aislop` stage and continues):

```sh
npm ci
bash scripts/check_pr.sh
```

Note that `scripts/check_pr.sh` does not run Quint specification checks. To run the equivalent of CI's `Quint Specification Check` locally (after `npm ci`), execute the Quint typecheck, tests, random simulation, mutant violation checks, and ITF corpus drift checks defined in [.github/workflows/ci.yml](.github/workflows/ci.yml):

```sh
python3 scripts/gen_mbt_corpus.py --quint node_modules/.bin/quint --check
python3 scripts/gen_shell_itf_corpus.py --quint node_modules/.bin/quint --check
npx quint run --max-steps=20 --max-samples=2000 --invariant=inv verification/quint/shell_delivery_stop/shell_delivery_stop.qnt
npx quint typecheck verification/quint/worksteal.qnt
npx quint test verification/quint/worksteal_tests.qnt
```

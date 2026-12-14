# Anti-Copyleft and License Compliance Policy

> Language: **English** | [日本語](license-and-copyleft-policy.ja.md)

This document defines the policy for preventing GPL / AGPL / LGPL and other copyleft contamination in `ideo-plus/worksteal`, along with the operational procedure for dependency license verification using `cargo-deny`.

## 1. Coding Guidelines (Prohibition of Copyleft and Unknown-Provenance Code)

1. **Prohibited Licenses**: Never introduce strong or weak copyleft licenses (such as GPL, AGPL, or LGPL) or code whose license or provenance is unknown.
2. **Scope of the Clean-Room Policy**: Prohibitions apply beyond Rust crate dependencies. All of the following are subject to clean-room rules:
   - Copying code snippets from external repositories, articles, or Q&A sites
   - Reference porting of structures or algorithms while reading existing implementations
   - Code produced by AI, code generators, or macro-expansion tools
   - Verification scripts, CI workflows, and auxiliary tools (including `tools/syn-check`)
3. **Dual- and Triple-Licensed Dependencies**: When a dependency offers selectable disjunctive licenses (e.g., `MIT OR Apache-2.0 OR LGPL-2.1-or-later`), accept it only if it can be satisfied exclusively by an approved permissive license (such as `MIT` or `Apache-2.0`). Never add the copyleft option to `allow`.
4. **No Unauthorized Exceptions**: If adding or updating a dependency flags a copyleft or unlisted license, never unilaterally add it to `allow` or `exceptions` in `deny.toml`. Instead, trace the dependency path, select a permissive alternative, or escalate to the repository owner.

## 2. Dependency and License Verification via `cargo-deny`

The root [deny.toml](../../deny.toml) (`cargo-deny 0.20.2`, `[graph] all-features = true`) is the single source of truth used to check both the root workspace and `tools/syn-check`.

- **`[licenses]`**: With `include-dev = true`, crates reachable only through `dev-dependencies` are also checked. An explicit `allow` list permits only permissive licenses (`MIT`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `Unicode-3.0`). No copyleft licenses are listed. Only internal workspace crates with `publish = false` are exempted via `[licenses.private] ignore = true`.
- **`[bans]`**: Denies wildcard version requirements (`wildcards = "deny"`, with `allow-wildcard-paths = true` only for workspace path dependencies) and warns on duplicate versions (`multiple-versions = "warn"`).
- **`[sources]`**: Denies unknown registries outside `crates.io` and unknown Git sources (`unknown-registry = "deny"`, `unknown-git = "deny"`).

### Local Execution (Offline, Non-Compiling)

This check runs automatically as Stage 4 of `scripts/check_pr.sh`, and can also be run standalone offline (inspecting only `Cargo.lock` and cached metadata without compiling):

```sh
cargo deny --offline --locked check licenses bans sources
cargo deny --offline --locked --workspace --config deny.toml --manifest-path tools/syn-check/Cargo.toml check licenses bans sources
```

In CI, the check is isolated into the standalone workflow [.github/workflows/cargo-deny.yml](../../.github/workflows/cargo-deny.yml) so that it does not impact existing required gates (`CI Gate`, `Lean Verify Gate`, and Merge Queue). It runs the same `cargo-deny@0.20.2` checks on dependency manifest / `Cargo.lock` / `deny.toml` changes (`pull_request` and `push` path filters), on a weekly `schedule`, and via manual `workflow_dispatch` (avoiding unnecessary runs on unrelated PRs).

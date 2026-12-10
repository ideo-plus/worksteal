#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT_DIR}"

run_heavy() {
  if command -v heavy-queue >/dev/null 2>&1; then
    heavy-queue run -- "$@"
  else
    "$@"
  fi
}

echo "==> [1/7] Docs & Spec Consistency"
python3 scripts/check_docs_consistency.py

echo "==> [2/7] syn-check suppression comment prohibition gate"
if git grep -n -I -i -E '(//[/!]?|/\*[*!]?)[[:space:]]*syn-check:|^[[:space:]]*(\*[[:space:]]*)?syn-check:' -- 'crates/*.rs' 'crates/**/*.rs'; then
  echo "ERROR: syn-check suppression comments are strictly forbidden in crates/." >&2
  exit 1
fi

echo "==> [3/7] rustfmt check (root workspace and tools/syn-check)"
cargo fmt --all -- --check
cargo fmt --all --manifest-path tools/syn-check/Cargo.toml -- --check

echo "==> [4/7] clippy strict check (workspace, per-crate, and tools/syn-check)"
run_heavy cargo clippy --workspace --all-targets --locked -- -D warnings
for crate in worksteal-domain worksteal-runtime worksteal-cli; do
  run_heavy cargo clippy --locked -p "${crate}" --all-targets -- -D warnings
done
run_heavy cargo clippy --workspace --all-targets --locked --manifest-path tools/syn-check/Cargo.toml -- -D warnings

echo "==> [5/7] workspace tests with RUSTFLAGS=-D warnings"
run_heavy env RUSTFLAGS="-D warnings" cargo test --workspace --locked

echo "==> [6/7] tools/syn-check tests (including judge and negative controls)"
run_heavy env RUSTFLAGS="-D warnings" cargo test --quiet --locked --workspace --manifest-path tools/syn-check/Cargo.toml

echo "==> [7/7] tools/syn-check full scan of crates/ (JSON)"
run_heavy cargo run --quiet --release --locked --manifest-path tools/syn-check/Cargo.toml -- --format json crates > /dev/null
echo "syn-check: crates/ passed with 0 violations."

if [ -f "node_modules/aislop/dist/cli.js" ]; then
  echo "==> [8/8] aislop 0.24.0 self-test and scan gate"
  run_heavy npm run test:aislop
  run_heavy npm run check:aislop
else
  echo "WARNING: node_modules/aislop not installed; skipping aislop checks. Run 'npm ci' to enable local aislop verification." >&2
fi

LEAN_PATHS=(
  crates/worksteal-domain tools/syn-check/judge verification/lean-aeneas
  Cargo.toml Cargo.lock tools/syn-check/Cargo.toml tools/syn-check/Cargo.lock .github/workflows/ci.yml
)
lean_relevant_changes() {
  local base
  base="$(git merge-base HEAD origin/main 2>/dev/null || true)"
  # 基点を特定できない場合は安全側で検証を必須にする。
  [ -z "${base}" ] && return 0
  [ -n "$(git diff --name-only "${base}" -- "${LEAN_PATHS[@]}")" ] && return 0
  [ -n "$(git status --porcelain -- "${LEAN_PATHS[@]}")" ] && return 0
  return 1
}

if lean_relevant_changes; then
  echo "==> [9/9] lean-aeneas zero gates (drift, lake build, transitive axioms, sorry/admit)"
  # verify.sh は自身で heavy-queue --kind lean へ委譲するため、run_heavy で二重に包まない。
  bash verification/lean-aeneas/scripts/verify.sh
else
  echo "==> [9/9] lean-aeneas zero gates: skipped (no Lean-relevant changes against origin/main)"
fi

echo "check_pr.sh: ALL CHECKS PASSED."

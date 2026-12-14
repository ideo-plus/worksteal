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

echo "==> [1/11] Docs & Spec Consistency"
python3 -B scripts/check_docs_consistency.py
python3 -B -m unittest discover -s scripts/tests -t scripts

echo "==> [2/11] syn-check suppression comment prohibition gate"
if git grep -n -I -i -E '(//[/!]?|/\*[*!]?)[[:space:]]*syn-check:|^[[:space:]]*(\*[[:space:]]*)?syn-check:' -- 'crates/*.rs' 'crates/**/*.rs'; then
  echo "ERROR: syn-check suppression comments are strictly forbidden in crates/." >&2
  exit 1
fi

echo "==> [3/11] rustfmt check (root workspace and tools/syn-check)"
cargo fmt --all -- --check
cargo fmt --all --manifest-path tools/syn-check/Cargo.toml -- --check

echo "==> [4/11] cargo-deny check (licenses, bans, sources; root workspace and tools/syn-check)"
if ! cargo deny --version >/dev/null 2>&1; then
  echo "ERROR: cargo-deny is not installed. Install cargo-deny 0.20.2 (e.g. 'cargo install --locked --version 0.20.2 cargo-deny') and rerun." >&2
  exit 1
fi
cargo deny --offline --locked check licenses bans sources
cargo deny --offline --locked --workspace --config deny.toml --manifest-path tools/syn-check/Cargo.toml check licenses bans sources

echo "==> [5/11] clippy strict check (workspace, per-crate, and tools/syn-check)"
run_heavy cargo clippy --workspace --all-targets --locked -- -D warnings
for crate in worksteal-domain worksteal-runtime worksteal; do
  run_heavy cargo clippy --locked -p "${crate}" --all-targets -- -D warnings
done
run_heavy cargo clippy --workspace --all-targets --locked --manifest-path tools/syn-check/Cargo.toml -- -D warnings

echo "==> [6/11] workspace tests with RUSTFLAGS=-D warnings"
run_heavy env RUSTFLAGS="-D warnings" cargo test --workspace --locked

echo "==> [7/11] cargo package (--workspace --no-verify --offline) and isolated cargo install smoke"
run_heavy cargo package --workspace --no-verify --offline --allow-dirty
(
  install_root="$(mktemp -d)"
  trap 'rm -rf "${install_root}"' EXIT
  run_heavy cargo install --locked --path crates/worksteal-cli --root "${install_root}"
  "${install_root}/bin/worksteal" --help > /dev/null
  "${install_root}/bin/worksteal" --version > /dev/null
  "${install_root}/bin/worksteal" -V > /dev/null
)

echo "==> [8/11] tools/syn-check tests (including judge and negative controls)"
run_heavy env RUSTFLAGS="-D warnings" cargo test --quiet --locked --workspace --manifest-path tools/syn-check/Cargo.toml

echo "==> [9/11] tools/syn-check full scan of crates/ (JSON)"
run_heavy cargo run --quiet --release --locked --manifest-path tools/syn-check/Cargo.toml -- --format json crates > /dev/null
echo "syn-check: crates/ passed with 0 violations."

if [ -f "node_modules/aislop/dist/cli.js" ]; then
  echo "==> [10/11] aislop 0.24.0 self-test and scan gate"
  run_heavy npm run test:aislop
  run_heavy npm run check:aislop
else
  echo "WARNING: node_modules/aislop not installed; skipping aislop checks. Run 'npm ci' to enable local aislop verification." >&2
fi

LEAN_PATHS=(
  crates/worksteal-domain tools/syn-check/judge verification/lean-aeneas
  Cargo.toml Cargo.lock tools/syn-check/Cargo.toml tools/syn-check/Cargo.lock .github/workflows/ci.yml
)
# 戻り値：0 = 検証が必要、1 = 不要。Git の検査自体が失敗した場合は、変更なしと見なさずスクリプトを終了する。
lean_relevant_changes() {
  local base diff_rc status_out
  # 基点を特定できない場合は安全側で検証を必須にする。
  base="$(git merge-base HEAD origin/main 2>/dev/null)" || return 0
  [ -n "${base}" ] || return 0
  # コミット済みの差分と作業ツリー（未コミットの変更）を、終了コードで判定する（0 = 差分なし、1 = 差分あり）。
  diff_rc=0
  git diff --quiet "${base}" -- "${LEAN_PATHS[@]}" || diff_rc=$?
  case "${diff_rc}" in
    0) ;;
    1) return 0 ;;
    *)
      echo "ERROR: git diff failed (exit ${diff_rc}) while detecting Lean-relevant changes." >&2
      exit 1
      ;;
  esac
  # 未追跡ファイルは Git の表示設定（status.showUntrackedFiles）に関係なく検出する。
  if ! status_out="$(git status --porcelain --untracked-files=all -- "${LEAN_PATHS[@]}")"; then
    echo "ERROR: git status failed while detecting Lean-relevant changes." >&2
    exit 1
  fi
  [ -n "${status_out}" ] && return 0
  return 1
}

if lean_relevant_changes; then
  echo "==> [11/11] lean-aeneas zero gates (drift, lake build, transitive axioms, sorry/admit)"
  # verify.sh は自身で heavy-queue --kind lean へ委譲するため、run_heavy で二重に包まない。
  bash verification/lean-aeneas/scripts/verify.sh
else
  echo "==> [11/11] lean-aeneas zero gates: skipped (no Lean-relevant changes against origin/main)"
fi

echo "check_pr.sh: ALL CHECKS PASSED."

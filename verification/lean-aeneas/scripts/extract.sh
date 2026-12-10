#!/usr/bin/env bash
set -euo pipefail
unset CDPATH

LEAN_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
REPO_ROOT="$(cd "${LEAN_DIR}/../.." && pwd -P)"
DOMAIN_DIR="${REPO_ROOT}/crates/worksteal-domain"

in_ticket() {
  [ "${GITHUB_ACTIONS:-}" = "true" ] && return 0
  local ticket="${HEAVY_QUEUE_HELD:-}"
  [ -n "${ticket}" ] && [ -f "${ticket}" ] && [ -f "${ticket}.started" ] || return 1
  grep -q '"kind": "lean"' "${ticket}" || grep -q '"exclusive": true' "${ticket}"
}

if ! in_ticket; then
  if command -v heavy-queue >/dev/null 2>&1; then
    exec heavy-queue run --kind lean -- bash "${BASH_SOURCE[0]}" "$@"
  elif [ -x "${HOME}/.local/bin/heavy-queue" ]; then
    exec "${HOME}/.local/bin/heavy-queue" run --kind lean -- bash "${BASH_SOURCE[0]}" "$@"
  else
    echo "ERROR: heavy-queue not found; local Lean/Charon/Aeneas runs require heavy-queue --kind lean." >&2
    exit 2
  fi
fi

bash "${LEAN_DIR}/scripts/ensure_aeneas.sh"
AENEAS_ROOT="$(cd "${LEAN_DIR}/.aeneas" && pwd -P)"
# lakefile.lean が読み込むバックエンドと同一インストールの実行ファイルを絶対パスで使う（charon-driver 解決用に PATH も先頭へ置く）。
export PATH="${AENEAS_ROOT}:${PATH}"
CHARON_BIN="${AENEAS_ROOT}/charon"
AENEAS_BIN="${AENEAS_ROOT}/aeneas"

# 実行ごとに専用の出力ディレクトリを使い、並行実行が互いの入力を削除しないようにする。
TMP_BASE="$(cd "${TMPDIR:-/tmp}" && pwd -P)"
OUT_DIR="$(mktemp -d "${TMP_BASE}/worksteal-aeneas-extract.XXXXXX")"
TMP_MODEL=""
cleanup() {
  rm -rf "${OUT_DIR}"
  if [ -n "${TMP_MODEL}" ]; then
    rm -f "${TMP_MODEL}"
  fi
}
trap cleanup EXIT

echo "==> [Charon] Extracting LLBC from crates/worksteal-domain"
(
  cd "${DOMAIN_DIR}"
  "${CHARON_BIN}" cargo --preset aeneas --dest-file "${OUT_DIR}/WorkstealDomain.llbc" -- --lib
)

echo "==> [Aeneas] Translating LLBC to Lean 4"
"${AENEAS_BIN}" \
  -backend lean \
  -use-lean-modules false \
  -loops-to-rec \
  -warnings-as-errors \
  -dest "${OUT_DIR}" \
  "${OUT_DIR}/WorkstealDomain.llbc"

if [ ! -f "${OUT_DIR}/WorkstealDomain.lean" ]; then
  echo "ERROR: Expected ${OUT_DIR}/WorkstealDomain.lean was not generated." >&2
  ls -la "${OUT_DIR}" >&2
  exit 1
fi

if [ "${1:-}" = "--check" ]; then
  echo "==> [Drift Check] Comparing freshly extracted WorkstealDomain.lean against the committed (HEAD) copy"
  COMMITTED="${OUT_DIR}/WorkstealDomain.committed.lean"
  git -C "${REPO_ROOT}" show "HEAD:verification/lean-aeneas/WorkstealDomain.lean" > "${COMMITTED}"
  diff -u "${COMMITTED}" "${OUT_DIR}/WorkstealDomain.lean"
  # assume-unchanged 等で git diff が隠す編集も検出できるよう、作業ツリーのモデルをバイト単位で HEAD と比較する。
  # FIFO 等の非通常ファイルで cmp が待ち続けないよう、先に種別を検査する。
  if [ ! -f "${LEAN_DIR}/WorkstealDomain.lean" ] || [ -L "${LEAN_DIR}/WorkstealDomain.lean" ]; then
    echo "ERROR: ${LEAN_DIR}/WorkstealDomain.lean must be a regular file." >&2
    exit 1
  fi
  if ! cmp -s "${COMMITTED}" "${LEAN_DIR}/WorkstealDomain.lean"; then
    echo "ERROR: working-tree WorkstealDomain.lean differs from HEAD; commit the regenerated model before verifying." >&2
    exit 1
  fi
  echo "Drift check passed: 0 differences."
else
  if [ -L "${LEAN_DIR}/WorkstealDomain.lean" ] || { [ -e "${LEAN_DIR}/WorkstealDomain.lean" ] && [ ! -f "${LEAN_DIR}/WorkstealDomain.lean" ]; }; then
    echo "ERROR: ${LEAN_DIR}/WorkstealDomain.lean must be a regular file." >&2
    exit 1
  fi
  TMP_MODEL="$(mktemp "${LEAN_DIR}/.WorkstealDomain.lean.XXXXXX")"
  cp "${OUT_DIR}/WorkstealDomain.lean" "${TMP_MODEL}"
  mv -f "${TMP_MODEL}" "${LEAN_DIR}/WorkstealDomain.lean"
  TMP_MODEL=""
  echo "Updated ${LEAN_DIR}/WorkstealDomain.lean"
fi

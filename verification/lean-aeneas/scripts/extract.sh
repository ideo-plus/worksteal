#!/usr/bin/env bash
set -euo pipefail
unset CDPATH

LEAN_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
REPO_ROOT="$(cd "${LEAN_DIR}/../.." && pwd -P)"

# 手元では Charon と Aeneas の抽出を Mac 全体で同時に 1 本に絞る（Issue #107）。ロックを持っていなければ、
# ロックを取ってからこのスクリプトを流し直す。2 本目は 1 本目が終わるまで待つ。ロックの中から呼ばれた場合と
# GitHub Actions では、ロックを取らずにそのまま流す。既定のロックファイルは、ほかのリポジトリ（fraktor-rs・fraktory）の
# Lean の抽出とも共通の置き場で、リポジトリをまたいでも Mac 全体で 1 本になる。
LOCK_FILE="${WORKSTEAL_LEAN_LOCK_FILE:-${HOME}/.cache/lean/lean.lock}"
if [ "${GITHUB_ACTIONS:-}" != "true" ] && [ "${WORKSTEAL_LEAN_LOCK_HELD:-}" != "${LOCK_FILE}" ]; then
  mkdir -p "$(dirname "${LOCK_FILE}")"
  WORKSTEAL_LEAN_LOCK_HELD="${LOCK_FILE}" exec python3 -I "${LEAN_DIR}/scripts/lean_lock.py" "${LOCK_FILE}" \
    bash "${BASH_SOURCE[0]}" "$@"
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

# 抽出対象：「クレートのディレクトリ（リポジトリ相対）」と「生成する Lean モデル名」の組。
TARGETS=(
  "crates/worksteal-domain:WorkstealDomain"
  "tools/syn-check/judge:SynCheckJudge"
)

extract_one() {
  local crate_rel="$1" model="$2"
  echo "==> [Charon] Extracting LLBC from ${crate_rel}"
  (
    cd "${REPO_ROOT}/${crate_rel}"
    "${CHARON_BIN}" cargo --preset aeneas --dest-file "${OUT_DIR}/${model}.llbc" -- --lib
  )

  echo "==> [Aeneas] Translating ${model}.llbc to Lean 4"
  "${AENEAS_BIN}" \
    -backend lean \
    -use-lean-modules false \
    -loops-to-rec \
    -warnings-as-errors \
    -dest "${OUT_DIR}" \
    "${OUT_DIR}/${model}.llbc"

  if [ ! -f "${OUT_DIR}/${model}.lean" ]; then
    echo "ERROR: Expected ${OUT_DIR}/${model}.lean was not generated." >&2
    ls -la "${OUT_DIR}" >&2
    exit 1
  fi
}

check_drift() {
  local model="$1"
  echo "==> [Drift Check] Comparing freshly extracted ${model}.lean against the committed (HEAD) copy"
  local committed="${OUT_DIR}/${model}.committed.lean"
  git -C "${REPO_ROOT}" show "${CHECK_COMMIT}:verification/lean-aeneas/${model}.lean" > "${committed}"
  diff -u "${committed}" "${OUT_DIR}/${model}.lean"
  # assume-unchanged 等で git diff が隠す編集も検出できるよう、作業ツリーのモデルをバイト単位で HEAD と比較する。
  # FIFO 等の非通常ファイルで cmp が待ち続けないよう、先に種別を検査する。
  if [ ! -f "${LEAN_DIR}/${model}.lean" ] || [ -L "${LEAN_DIR}/${model}.lean" ]; then
    echo "ERROR: ${LEAN_DIR}/${model}.lean must be a regular file." >&2
    exit 1
  fi
  if ! cmp -s "${committed}" "${LEAN_DIR}/${model}.lean"; then
    echo "ERROR: working-tree ${model}.lean differs from HEAD; commit the regenerated model before verifying." >&2
    exit 1
  fi
  echo "Drift check passed for ${model}.lean: 0 differences."
}

install_model() {
  local model="$1"
  if [ -L "${LEAN_DIR}/${model}.lean" ] || { [ -e "${LEAN_DIR}/${model}.lean" ] && [ ! -f "${LEAN_DIR}/${model}.lean" ]; }; then
    echo "ERROR: ${LEAN_DIR}/${model}.lean must be a regular file." >&2
    exit 1
  fi
  TMP_MODEL="$(mktemp "${LEAN_DIR}/.${model}.lean.XXXXXX")"
  cp "${OUT_DIR}/${model}.lean" "${TMP_MODEL}"
  mv -f "${TMP_MODEL}" "${LEAN_DIR}/${model}.lean"
  TMP_MODEL=""
  echo "Updated ${LEAN_DIR}/${model}.lean"
}

# ドリフト検査は、抽出前に一度だけ解決したコミットに対して全モデルを比較する（途中でコミットが進んでも、
# 異なるコミットのモデルどうしを組み合わせて合格にしない）。
CHECK_COMMIT=""
if [ "${1:-}" = "--check" ]; then
  CHECK_COMMIT="$(git -C "${REPO_ROOT}" rev-parse --verify "HEAD^{commit}")"
fi

for target in "${TARGETS[@]}"; do
  extract_one "${target%%:*}" "${target##*:}"
done

for target in "${TARGETS[@]}"; do
  if [ "${1:-}" = "--check" ]; then
    check_drift "${target##*:}"
  else
    install_model "${target##*:}"
  fi
done

if [ "${1:-}" = "--check" ]; then
  if [ "$(git -C "${REPO_ROOT}" rev-parse --verify "HEAD^{commit}")" != "${CHECK_COMMIT}" ]; then
    echo "ERROR: HEAD moved during the drift check (was ${CHECK_COMMIT}); rerun the check." >&2
    exit 1
  fi
  echo "Drift check compared every model against commit ${CHECK_COMMIT}."
fi

#!/usr/bin/env bash
set -euo pipefail
unset CDPATH

LEAN_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
LINK_PATH="${LEAN_DIR}/.aeneas"

# 実行ファイル（aeneas / charon）と Lean バックエンドが同一インストールに揃っていることを検証する。
is_complete_install() {
  [ -f "$1/aeneas" ] && [ -x "$1/aeneas" ] && [ -f "$1/charon" ] && [ -x "$1/charon" ] && [ -f "$1/backends/lean/lakefile.lean" ] && [ -r "$1/backends/lean/lakefile.lean" ]
}

resolve_aeneas_dir() {
  if [ -n "${AENEAS_DIR:-}" ]; then
    local explicit_dir
    explicit_dir="$(cd "${AENEAS_DIR}" && pwd -P)"
    if ! is_complete_install "${explicit_dir}"; then
      echo "ERROR: AENEAS_DIR=${AENEAS_DIR} must contain executable aeneas, charon and backends/lean." >&2
      return 1
    fi
    echo "${explicit_dir}"
    return 0
  fi
  if command -v aeneas >/dev/null 2>&1; then
    local bin_path
    bin_path="$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$(command -v aeneas)")"
    local root_dir
    root_dir="$(dirname "${bin_path}")"
    if is_complete_install "${root_dir}"; then
      echo "${root_dir}"
      return 0
    fi
  fi
  echo "ERROR: Aeneas installation not found. Set AENEAS_DIR or install aeneas/charon in PATH." >&2
  return 1
}

TARGET_DIR="$(resolve_aeneas_dir)"
if [ -L "${LINK_PATH}" ]; then
  CURRENT="$(readlink "${LINK_PATH}")"
  if [ "${CURRENT}" = "${TARGET_DIR}" ]; then
    exit 0
  fi
elif [ -e "${LINK_PATH}" ]; then
  echo "ERROR: ${LINK_PATH} exists and is not a symlink." >&2
  exit 1
fi

# 並行実行でも削除と作成の間に隙間ができないよう、一時リンクを作ってから rename で原子的に置き換える。
python3 - "${TARGET_DIR}" "${LINK_PATH}" <<'PY'
import os
import sys

target, link = sys.argv[1], sys.argv[2]
tmp = f"{link}.tmp.{os.getpid()}"
os.symlink(target, tmp)
try:
    os.replace(tmp, link)
except BaseException:
    os.unlink(tmp)
    raise
PY

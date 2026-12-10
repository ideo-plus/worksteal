#!/usr/bin/env bash
set -euo pipefail
unset CDPATH

LEAN_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
LINK_PATH="${LEAN_DIR}/.aeneas"

resolve_aeneas_dir() {
  if [ -n "${AENEAS_DIR:-}" ] && [ -d "${AENEAS_DIR}/backends/lean" ]; then
    (cd "${AENEAS_DIR}" && pwd -P)
    return 0
  fi
  if command -v aeneas >/dev/null 2>&1; then
    local bin_path
    bin_path="$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$(command -v aeneas)")"
    local root_dir
    root_dir="$(dirname "${bin_path}")"
    if [ -d "${root_dir}/backends/lean" ]; then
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
  rm -f "${LINK_PATH}"
elif [ -e "${LINK_PATH}" ]; then
  echo "ERROR: ${LINK_PATH} exists and is not a symlink." >&2
  exit 1
fi

ln -s "${TARGET_DIR}" "${LINK_PATH}"

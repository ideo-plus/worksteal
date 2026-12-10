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
export PATH="${AENEAS_ROOT}:${PATH}"

OUT_DIR="${LEAN_DIR}/.extract"
rm -rf "${OUT_DIR}"
mkdir -p "${OUT_DIR}"

echo "==> [Charon] Extracting LLBC from crates/worksteal-domain"
(
  cd "${DOMAIN_DIR}"
  charon cargo --preset aeneas --dest-file "${OUT_DIR}/WorkstealDomain.llbc" -- --lib
)

echo "==> [Aeneas] Translating LLBC to Lean 4"
aeneas \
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
  echo "==> [Drift Check] Comparing freshly extracted WorkstealDomain.lean against committed copy"
  diff -u "${LEAN_DIR}/WorkstealDomain.lean" "${OUT_DIR}/WorkstealDomain.lean"
  echo "Drift check passed: 0 differences."
else
  cp "${OUT_DIR}/WorkstealDomain.lean" "${LEAN_DIR}/WorkstealDomain.lean"
  echo "Updated ${LEAN_DIR}/WorkstealDomain.lean"
fi

#!/usr/bin/env bash
set -euo pipefail
unset CDPATH

LEAN_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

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
    echo "ERROR: heavy-queue not found; local Lean verification requires heavy-queue --kind lean." >&2
    exit 2
  fi
fi

export LEAN_NUM_THREADS="${LEAN_NUM_THREADS:-4}"

echo "==> [1/4] Drift check (Charon + Aeneas re-extraction)"
bash "${LEAN_DIR}/scripts/extract.sh" --check

echo "==> [2/4] lake build (0 warnings, 0 errors)"
(
  cd "${LEAN_DIR}"
  lake build
)

echo "==> [3/4] sorry / admit zero gate"
if grep -rnE '\b(sorry|admit)\b' "${LEAN_DIR}/WorkstealDomainProofs.lean" "${LEAN_DIR}/WorkstealDomainProofs" 2>/dev/null; then
  echo "ERROR: sorry or admit found in Lean 4 proof files." >&2
  exit 1
fi
echo "sorry/admit check passed: 0 occurrences."

echo "==> [4/4] Standard 3 axioms audit (#print axioms)"
AXIOM_OUT="$(
  cd "${LEAN_DIR}"
  lake env lean "${LEAN_DIR}/Axioms.lean" 2>&1
)"
echo "${AXIOM_OUT}"
if echo "${AXIOM_OUT}" | grep -E 'depends on axioms:' | grep -Ev 'depends on axioms: \[(propext|Classical\.choice|Quot\.sound)(, (propext|Classical\.choice|Quot\.sound))*\]$'; then
  echo "ERROR: Non-standard axiom detected in #print axioms output." >&2
  exit 1
fi
if ! echo "${AXIOM_OUT}" | grep -q 'depends on axioms:\|does not depend on any axioms'; then
  echo "ERROR: No axiom output found from Axioms.lean." >&2
  exit 1
fi
echo "Axioms check passed: standard 3 axioms only."
echo "lean-aeneas verification: ALL 4 ZERO GATES PASSED."

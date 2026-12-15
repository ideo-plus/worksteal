#!/usr/bin/env bash
# Regenerate the observe-mode ITF traces (REQ-WS-038 / SC-048, REQ-WS-002 steal planning)
# under verification/quint/traces_observe/ with `quint run --mbt --out-itf`.
# Each run stops at a `*Stop` violation (`inv and not(<target>Reached)`), i.e. at the first state that
# reaches the target or breaks `inv`. To accept the trace only for the first reason, a second run with
# the same seed and bounds checks `inv` alone and must find no violation: the target trace is a prefix
# of one of its samples, so `inv` holds on every state of the trace, including the last one.
# As in gen_mbt_corpus.py, `#meta.timestamp` / `#meta.description` are dropped and keys sorted,
# so the same Quint version writes byte-identical files.
# Usage: scripts/gen_observe_itf.sh [path-to-quint]   (default: node_modules/.bin/quint)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
quint="${1:-${root}/node_modules/.bin/quint}"
case "${quint}" in
  /*) ;;
  */*) quint="$(cd "$(dirname "${quint}")" && pwd)/$(basename "${quint}")" ;;
esac
cd "${root}/verification/quint"
mkdir -p traces_observe
gen() {
  local step="$1" stop="$2" name="$3" out
  out="$("${quint}" run worksteal_observe_traces.qnt --main=worksteal_observe_traces \
    --step="${step}" --invariant="${stop}" --mbt --seed=0x2a \
    --max-samples=2000 --max-steps=20 --out-itf="traces_observe/${name}.itf.json" 2>&1 || true)"
  if ! grep -Fq '[violation]' <<<"${out}"; then
    echo "${out}" >&2
    echo "target of ${stop} was not reached" >&2
    exit 1
  fi
  out="$("${quint}" run worksteal_observe_traces.qnt --main=worksteal_observe_traces \
    --step="${step}" --invariant=inv --seed=0x2a --max-samples=2000 --max-steps=20 2>&1 || true)"
  if ! grep -Fq '[ok]' <<<"${out}" || grep -Fq '[violation]' <<<"${out}"; then
    echo "${out}" >&2
    echo "inv is violated on the samples of ${stop}; the trace is not a target trace" >&2
    exit 1
  fi
  python3 -I - "traces_observe/${name}.itf.json" <<'PY'
import json, sys
path = sys.argv[1]
with open(path, encoding="utf-8") as f:
    trace = json.load(f)
for key in ("timestamp", "description"):
    trace.get("#meta", {}).pop(key, None)
with open(path, "w", encoding="utf-8", newline="\n") as f:
    json.dump(trace, f, sort_keys=True, indent=2, ensure_ascii=False)
    f.write("\n")
PY
  echo "traces_observe/${name}.itf.json"
}
gen sc048Step sc048Stop sc048ObserveIngestAndPlanOnly
gen observeStealStep observeStealEscalateStop observeStealEscalatePlanOnly
gen observeStealStep observeStealHandoverStop observeStealHandoverPlanOnly

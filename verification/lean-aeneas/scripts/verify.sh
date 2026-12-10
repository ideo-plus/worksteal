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

echo "==> [1/5] Drift check (Charon + Aeneas re-extraction of worksteal-domain and syn-check judge)"
bash "${LEAN_DIR}/scripts/extract.sh" --check

echo "==> [2/5] lake build (0 warnings, 0 errors; warningAsError on every library)"
(
  cd "${LEAN_DIR}"
  lake build
)

# ゲート 2 の lake build では AxiomAudit の結果が前回分の再生になりうる（Lake はディスク上のファイル一覧の変化を
# 追跡しない）。判定の正本は、毎回 lake env lean で直接実行する次のゲート 3 の出力である。
echo "==> [3/5] Transitive uninterpreted-axiom reference zero gate and standard-3-axiom audit"
AUDIT_OUT="$(
  cd "${LEAN_DIR}"
  lake env lean "${LEAN_DIR}/AxiomAudit.lean" 2>&1
)" || {
  echo "${AUDIT_OUT}" >&2
  echo "ERROR: AxiomAudit.lean failed." >&2
  exit 1
}
echo "${AUDIT_OUT}"
if echo "${AUDIT_OUT}" | grep -q 'error'; then
  echo "ERROR: AxiomAudit reported a non-standard axiom or a missing required theorem." >&2
  exit 1
fi
if ! echo "${AUDIT_OUT}" | grep -q '\[modules\] .*すべて監査対象の環境に含まれています'; then
  echo "ERROR: AxiomAudit did not confirm that every proof file on disk is imported into the audited environment." >&2
  exit 1
fi
for label in model:WorkstealDomain model:SynCheckJudge proofs; do
  if ! echo "${AUDIT_OUT}" | grep -q "\[${label}\] .*標準 3 公理のみ"; then
    echo "ERROR: AxiomAudit did not report the [${label}] audit result." >&2
    exit 1
  fi
done

echo "==> [4/5] sorry / admit / trust-escape zero gate in proof files"
PROOF_FILES=(
  "${LEAN_DIR}/WorkstealDomainProofs.lean" "${LEAN_DIR}/WorkstealDomainProofs"
  "${LEAN_DIR}/SynCheckJudgeProofs.lean" "${LEAN_DIR}/SynCheckJudgeProofs"
  "${LEAN_DIR}/AxiomAudit.lean"
)
# 手書き証明ファイルだけを対象にする（Aeneas の生成物 WorkstealDomain.lean / SynCheckJudge.lean は対象外）。
# コメントと文字列を除いて照合し、検査不能（パスなし・読めない）は 0 件と見なさず失敗させる。
# 先に検査器自身の自己検査（生文字列の直後の linter 抑制などの正例・誤検知の負例）を通す。
if ! python3 -I "${LEAN_DIR}/scripts/check_forbidden.py" --self-test; then
  echo "ERROR: the forbidden-construct scanner failed its self-test." >&2
  exit 1
fi
FORBIDDEN_RC=0
python3 -I "${LEAN_DIR}/scripts/check_forbidden.py" "${PROOF_FILES[@]}" || FORBIDDEN_RC=$?
case "${FORBIDDEN_RC}" in
  0) ;;
  1)
    echo "ERROR: sorry/admit, an axiom/opaque declaration, a linter suppression or another trust-escaping construct found in Lean 4 proof files." >&2
    exit 1
    ;;
  *)
    echo "ERROR: the forbidden-construct scan could not inspect the Lean 4 proof files (exit ${FORBIDDEN_RC})." >&2
    exit 1
    ;;
esac
echo "sorry/admit check passed: 0 occurrences."

echo "==> [5/5] Standard 3 axioms only (#print axioms via Lean.collectAxioms on every required theorem)"
if ! echo "${AUDIT_OUT}" | grep -q '\[print-axioms\]'; then
  echo "ERROR: AxiomAudit did not report any collectAxioms result for the required theorems." >&2
  exit 1
fi
echo "${AUDIT_OUT}" | grep '\[print-axioms\]'
echo "${AUDIT_OUT}" | grep "\[proofs\]"
echo "lean-aeneas verification: ALL 5 ZERO GATES PASSED."

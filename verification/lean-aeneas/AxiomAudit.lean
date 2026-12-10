import WorkstealDomain
import SynCheckJudge
import WorkstealDomainProofs
import SynCheckJudgeProofs

/-! 公理監査（ゼロゲート）。

1. 推移的な未解釈公理参照 0：抽出モデル（`worksteal_domain` / `syn_check_judge`）の `.Insts.` 以外の全定義から
   依存関係を推移的にたどり、標準 3 公理（`propext`・`Classical.choice`・`Quot.sound`）以外の公理
   （Aeneas が生成した `axiom`、`sorryAx`、`Lean.ofReduceBool` など）に到達しないことを検査する。
2. 証明の公理限定：証明名前空間の全定理について同じ検査を行い、必須定理がすべて存在することを確かめる
   （改名・削除で監査をすり抜けることを防ぐ）。

手書きの `#print axioms` 一覧に頼らず、名前空間全体を走査する。 -/

open Lean Elab Command

namespace AxiomAudit

/-- 許可する公理（標準 3 公理）。 -/
def allowedAxioms : List Name := [``propext, ``Classical.choice, ``Quot.sound]

/-- 抽出モデルの名前空間。 -/
def modelPrefixes : List Name := [`worksteal_domain, `syn_check_judge]

/-- 証明の名前空間。 -/
def proofPrefixes : List Name := [`WorkstealDomainProofs, `SynCheckJudgeProofs]

/-- 存在を必須とする定理。 -/
def requiredTheorems : List Name := [
  `WorkstealDomainProofs.no_double_assignment,
  `WorkstealDomainProofs.no_double_lease,
  `WorkstealDomainProofs.repo_worker_cap_preserved,
  `WorkstealDomainProofs.reload_rejects_shrink_below_busy,
  `WorkstealDomainProofs.stale_epoch_rejected,
  `WorkstealDomainProofs.stale_epoch_rejected_complete,
  `WorkstealDomainProofs.stale_epoch_rejected_update,
  `WorkstealDomainProofs.blocked_task_never_assigned,
  `WorkstealDomainProofs.pr_uniqueness_rejects_link,
  `WorkstealDomainProofs.has_active_pr_conflict_spec,
  `WorkstealDomainProofs.find_task_index_spec,
  `WorkstealDomainProofs.saturating_increment_spec,
  `WorkstealDomainProofs.poison_pill_escalated,
  `WorkstealDomainProofs.wellFormed_new,
  `SynCheckJudgeProofs.Complexity.judge_complexity_spec,
  `SynCheckJudgeProofs.Complexity.judge_complexity_ok_iff,
  `SynCheckJudgeProofs.Complexity.judge_complexity_monotone_metrics,
  `SynCheckJudgeProofs.Complexity.judge_complexity_antitone_thresholds,
  `SynCheckJudgeProofs.DomainPolicy.domain_prod_denies_all,
  `SynCheckJudgeProofs.DomainPolicy.shell_prod_denied_iff,
  `SynCheckJudgeProofs.DomainPolicy.scope_strictness_monotone,
  `SynCheckJudgeProofs.LayerBoundary.domain_only_domain,
  `SynCheckJudgeProofs.LayerBoundary.no_upward_dependency,
  `SynCheckJudgeProofs.LockCallback.judge_lock_sequence_spec,
  `SynCheckJudgeProofs.LockCallback.specFirst_sound,
  `SynCheckJudgeProofs.LockCallback.specFirst_first,
  `SynCheckJudgeProofs.LockCallback.specFirst_none,
  `SynCheckJudgeProofs.LockCallback.specFirst_append
]

/-- 名前の成分に `Insts` を含むか（derive 由来のトレイト実装とその補助定義）。 -/
def isInstsName (n : Name) : Bool :=
  n.components.any (· == `Insts)

structure State where
  visited : NameSet := {}
  /-- （到達した非標準公理、最初に到達した起点） -/
  found : Array (Name × Name) := #[]

/-- `root` から依存定数を推移的にたどり、公理を記録する（訪問済み集合は全起点で共有する）。 -/
partial def visit (env : Environment) (root : Name) (n : Name) : StateM State Unit := do
  if (← get).visited.contains n then return
  modify fun s => { s with visited := s.visited.insert n }
  match env.find? n with
  | some (.axiomInfo _) =>
    unless allowedAxioms.contains n do
      modify fun s => { s with found := s.found.push (n, root) }
  | some ci =>
    for c in ci.type.getUsedConstants do visit env root c
    if let some v := ci.value? (allowOpaque := true) then
      for c in v.getUsedConstants do visit env root c
    if let .inductInfo info := ci then
      for c in info.ctors do visit env root c
  | none => pure ()

/-- `prefixes` 配下の起点（`.Insts.` と公理宣言そのものを除く）を列挙する。 -/
def roots (env : Environment) (prefixes : List Name) : Array Name := Id.run do
  let mut out := #[]
  for (n, ci) in env.constants.toList do
    if prefixes.any (·.isPrefixOf n) && !isInstsName n then
      match ci with
      | .axiomInfo _ => pure ()
      | _ => out := out.push n
  return out

def audit (label : String) (prefixes : List Name) (minRoots : Nat) : CommandElabM Unit := do
  let env ← getEnv
  let rs := roots env prefixes
  let (_, st) := (rs.forM fun r => visit env r r).run {}
  if rs.size < minRoots then
    logError m!"[{label}] 監査対象が {rs.size} 件しかありません（下限 {minRoots} 件）。空振りの可能性があります。"
  if st.found.isEmpty then
    logInfo m!"[{label}] {rs.size} 件の起点から推移的にたどった公理は標準 3 公理のみです。"
  else
    for (ax, root) in st.found do
      logError m!"[{label}] 非標準公理 {ax} に {root} から到達しました。"

/-- 推移的な未解釈公理参照 0 の検査（抽出モデル）。 -/
elab "#audit_model_axioms" : command => audit "model" modelPrefixes 100

/-- 証明の公理限定と必須定理の存在検査。必須定理は Lean 自身の `collectAxioms`（`#print axioms` と同じ走査）でも
検査し、独自の走査と突き合わせる。 -/
elab "#audit_proof_axioms" : command => do
  let env ← getEnv
  for n in requiredTheorems do
    unless env.contains n do
      logError m!"[proofs] 必須定理 {n} が存在しません。"
      continue
    let axs ← liftCoreM (Lean.collectAxioms n)
    let bad := axs.filter (fun a => !allowedAxioms.contains a)
    if bad.isEmpty then
      logInfo (s!"[print-axioms] {n} depends on axioms: {axs.toList}" : String)
    else
      logError m!"[print-axioms] {n} は非標準公理 {bad.toList} に依存しています。"
  audit "proofs" proofPrefixes requiredTheorems.length

end AxiomAudit

#audit_model_axioms
#audit_proof_axioms

import WorkstealDomain
import SynCheckJudge
import WorkstealDomainProofs
import SynCheckJudgeProofs

/-! 公理監査（ゼロゲート）。

0. 対象の網羅：証明ディレクトリ配下のディスク上の全 `.lean` ファイルが、この監査の環境に import されている
   ことを検査する（ルートから import されないファイルの素通りを防ぐ）。
1. 推移的な未解釈公理参照 0：抽出モデル（`WorkstealDomain` / `SynCheckJudge` モジュール）の `.Insts.` 以外の
   全定義から依存関係を推移的にたどり、標準 3 公理（`propext`・`Classical.choice`・`Quot.sound`）以外の公理
   （Aeneas が生成した `axiom`、`sorryAx`、`Lean.ofReduceBool` など）に到達しないことを検査する。
2. 証明の公理限定：証明モジュールで定義された全定数（`private` を含み、名前による除外なし）について同じ検査を
   行い、公理宣言そのものも違反とする。必須定理がすべて存在することも確かめる（改名・削除による素通りを防ぐ）。

手書きの `#print axioms` 一覧に頼らず、定義モジュール単位で全体を走査する。 -/

open Lean Elab Command

namespace AxiomAudit

/-- 許可する公理（標準 3 公理）。 -/
def allowedAxioms : List Name := [``propext, ``Classical.choice, ``Quot.sound]

/-- 抽出モデルのモジュールと、起点数の下限（モジュールごとに独立に検査する）。 -/
def modelModules : List (Name × Nat) := [(`WorkstealDomain, 1000), (`SynCheckJudge, 100)]

/-- 手書き証明のモジュール接頭辞（ディスク上のディレクトリ名でもある）。 -/
def proofModulePrefixes : List Name := [`WorkstealDomainProofs, `SynCheckJudgeProofs]

/-- 存在を必須とする定理。 -/
def requiredTheorems : List Name := [
  `WorkstealDomainProofs.FencingEpoch.fencing_epoch_new_zero_rejected,
  `WorkstealDomainProofs.FencingEpoch.fencing_epoch_new_positive,
  `WorkstealDomainProofs.FencingEpoch.fencing_epoch_checked_next_monotonic,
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
  `WorkstealDomainProofs.wellFormed_witness,
  `WorkstealDomainProofs.bind_eq_ok,
  `WorkstealDomainProofs.wellFormed_iff_core,
  `WorkstealDomainProofs.wellFormed_congr,
  `WorkstealDomainProofs.wellFormed_basicStep,
  `WorkstealDomainProofs.wf_enqueue_task,
  `WorkstealDomainProofs.wf_link_pr_to_task,
  `WorkstealDomainProofs.wf_exclude_task,
  `WorkstealDomainProofs.wf_unexclude_task,
  `WorkstealDomainProofs.wf_reprioritize_task,
  `WorkstealDomainProofs.wf_set_pool_paused,
  `WorkstealDomainProofs.wf_pause_repo,
  `WorkstealDomainProofs.wf_resume_repo,
  `WorkstealDomainProofs.wf_complete_awaiting_task_manually,
  `WorkstealDomainProofs.wf_recover_escalated_task,
  `WorkstealDomainProofs.wf_verify_merged_issue_closures,
  `WorkstealDomainProofs.wf_tick_cooldown,
  `WorkstealDomainProofs.wf_promote_stale_prs,
  `WorkstealDomainProofs.wf_verify_fencing_and_complete,
  `WorkstealDomainProofs.wf_verify_fencing_and_update_status,
  `WorkstealDomainProofs.wf_on_merge_queue_entered,
  `WorkstealDomainProofs.wf_on_merge_queue_merged,
  `WorkstealDomainProofs.wf_on_merge_queue_ejected,
  `WorkstealDomainProofs.wf_schedule_next,
  `WorkstealDomainProofs.wf_steal_task,
  `WorkstealDomainProofs.wf_register_worker,
  `WorkstealDomainProofs.wf_recover_faulted_worker,
  `WorkstealDomainProofs.wf_enqueue_local_task,
  `WorkstealDomainProofs.wf_apply_max_workers_reload,
  `WorkstealDomainProofs.normalize_issue_list_ok,
  `WorkstealDomainProofs.contains_issue_loop_ok,
  `WorkstealDomainProofs.has_common_issue_loop_ok,
  `WorkstealDomainProofs.filter_internal_blockers_loop_ok,
  `WorkstealDomainProofs.has_active_issue_conflict_loop_ok,
  `WorkstealDomainProofs.task_new_ok,
  `WorkstealDomainProofs.issue_conflict_true,
  `WorkstealDomainProofs.pr_conflict_true,
  `WorkstealDomainProofs.issue_disjointness_preserved,
  `WorkstealDomainProofs.issue_disjointness_rejects_enqueue,
  `WorkstealDomainProofs.issue_disjointness_rejects_observation_new,
  `WorkstealDomainProofs.issue_disjointness_rejects_observation_existing,
  `WorkstealDomainProofs.blocked_task_never_assigned_step,
  `WorkstealDomainProofs.schedule_next_assigns_only_unblocked,
  `WorkstealDomainProofs.steal_task_assigns_only_unblocked,
  `WorkstealDomainProofs.pr_uniqueness_preserved,
  `WorkstealDomainProofs.pr_uniqueness_accepts_link,
  `WorkstealDomainProofs.pr_uniqueness_rejects_observation_new,
  `WorkstealDomainProofs.pr_uniqueness_rejects_observation_existing,
  `WorkstealDomainProofs.spec_of_nofail_ok,
  `WorkstealDomainProofs.normalize_issue_list_spec,
  `WorkstealDomainProofs.task_new_spec,
  `WorkstealDomainProofs.is_stale_observation_nofail,
  `WorkstealDomainProofs.has_duplicate_task_key_spec,
  `WorkstealDomainProofs.issue_conflict_true_spec,
  `WorkstealDomainProofs.issue_conflict_false_spec,
  `WorkstealDomainProofs.has_active_issue_conflict_sound,
  `WorkstealDomainProofs.pr_conflict_true_spec,
  `WorkstealDomainProofs.apply_github_observation_existing,
  `WorkstealDomainProofs.ignored_spec,
  `WorkstealDomainProofs.pr_uniqueness_rejects_observation_new_exact,
  `WorkstealDomainProofs.pr_uniqueness_rejects_observation_existing_exact,
  `WorkstealDomainProofs.wf_evaluate_heartbeat,
  `WorkstealDomainProofs.wf_fault_worker_and_release,
  `WorkstealDomainProofs.wf_evaluate_idle_or_completed_grace,
  `WorkstealDomainProofs.fault_worker_and_release_shape,
  `WorkstealDomainProofs.lease_wk_of_slot,
  `WorkstealDomainProofs.wf_schedule_and_steal,
  `WorkstealDomainProofs.wf_schedule_and_steal_frame,
  `WorkstealDomainProofs.schedule_and_steal_epoch_le,
  `WorkstealDomainProofs.schedule_next_frame,
  `WorkstealDomainProofs.steal_task_frame,
  `WorkstealDomainProofs.assign_frame,
  `WorkstealDomainProofs.wf_apply_github_observation,
  `WorkstealDomainProofs.wf_apply_observation_to_existing,
  `WorkstealDomainProofs.wf_obs_tail,
  `WorkstealDomainProofs.wf_apply_observed_state,
  `WorkstealDomainProofs.wf_update_existing_task_metadata,
  `WorkstealDomainProofs.wf_sync_task_blocked_state,
  `WorkstealDomainProofs.wf_observation_push,
  `WorkstealDomainProofs.wfcore_set_task,
  `WorkstealDomainProofs.wf_of_taskOk,
  `WorkstealDomainProofs.taskOk_self,
  `WorkstealDomainProofs.filter_internal_blockers_ok,
  `WorkstealDomainProofs.wellFormed_step,
  `WorkstealDomainProofs.wellFormed_mono_epoch,
  `WorkstealDomainProofs.step_epoch_le,
  `WorkstealDomainProofs.reachable_wellFormed,
  `WorkstealDomainProofs.no_double_assignment_reachable,
  `WorkstealDomainProofs.no_double_lease_reachable,
  `WorkstealDomainProofs.repo_worker_cap_reachable,
  `WorkstealDomainProofs.blocked_task_never_assigned_reachable,
  `WorkstealDomainProofs.schedule_and_steal_assigns_only_unblocked,
  `WorkstealDomainProofs.issue_disjointness_reachable,
  `WorkstealDomainProofs.pr_uniqueness_reachable,
  `WorkstealDomainProofs.poison_pill_escalated_fault_ok,
  `WorkstealDomainProofs.poison_pill_escalated_heartbeat,
  `WorkstealDomainProofs.poison_pill_escalated_on_ejected,
  `WorkstealDomainProofs.find_active_task_index_by_pr_spec,
  `WorkstealDomainProofs.schedulerWellFormed_new,
  `WorkstealDomainProofs.schedulerWellFormed_step,
  `WorkstealDomainProofs.schedReachable_wellFormed,
  `WorkstealDomainProofs.no_cross_repo_assignment,
  `WorkstealDomainProofs.no_cross_repo_assignment_reachable,
  `WorkstealDomainProofs.add_pool_rejects_cross_pool_worker,
  `WorkstealDomainProofs.scheduler_register_worker_rejects_unknown_repo,
  `WorkstealDomainProofs.scheduler_register_worker_rejects_duplicate,
  `WorkstealDomainProofs.has_worker_key_spec,
  `WorkstealDomainProofs.shares_worker_key_spec,
  `WorkstealDomainProofs.find_pool_index_spec,
  `WorkstealDomainProofs.poison_pill_escalated_fault,
  `WorkstealDomainProofs.fault_worker_and_release_nofail,
  `WorkstealDomainProofs.spill_spec,
  `WorkstealDomainProofs.poison_pill_escalated_observation,
  `WorkstealDomainProofs.poison_pill_escalated_observation_fresh,
  `WorkstealDomainProofs.observation_tail_fires,
  `WorkstealDomainProofs.apply_ejection_escalated_ok,
  `WorkstealDomainProofs.update_existing_task_metadata_keeps,
  `WorkstealDomainProofs.sync_task_blocked_state_keeps,
  `WorkstealDomainProofs.apply_observed_state_ejected,
  `WorkstealDomainProofs.apply_observed_state_ejected_fires,
  `WorkstealDomainProofs.observation_tail_concl,
  `WorkstealDomainProofs.poolStep_step,
  `WorkstealDomainProofs.poolStep_keys,
  `WorkstealDomainProofs.poolStep_noNewWorkers,
  `WorkstealDomainProofs.apply_max_workers_reload_keys,
  `WorkstealDomainProofs.apply_github_observation_kf,
  `WorkstealDomainProofs.schedule_and_steal_kf,
  `WorkstealDomainProofs.evaluate_heartbeat_kf,
  `WorkstealDomainProofs.register_worker_rk,
  `WorkstealDomainProofs.wf_escalate_task,
  `WorkstealDomainProofs.escalate_task_rejects_not_found,
  `WorkstealDomainProofs.escalate_task_rejects_terminal,
  `WorkstealDomainProofs.escalate_task_accepts,
  `WorkstealDomainProofs.restricted_action_escalated,
  `WorkstealDomainProofs.wf_complete_escalated_task,
  `WorkstealDomainProofs.complete_escalated_task_rejects_not_found,
  `WorkstealDomainProofs.complete_escalated_task_rejects_non_escalated,
  `WorkstealDomainProofs.escalated_preserved_by_observation,
  `WorkstealDomainProofs.escalated_obs_existing,
  `WorkstealDomainProofs.escalated_obs_tail,
  `WorkstealDomainProofs.apply_observed_state_escalated,
  `WorkstealDomainProofs.transition_task_to_merge_queue_escalated_ok,
  `WorkstealDomainProofs.transition_task_to_merged_escalated_ok,
  `WorkstealDomainProofs.escalate_task_kf,
  `WorkstealDomainProofs.complete_escalated_task_kf,
  `WorkstealDomainProofs.schedulerWellFormed_set_host_budget,
  `WorkstealDomainProofs.schedulerWellFormed_remove_pool,
  `WorkstealDomainProofs.schedulerWellFormed_add_pool,
  `WorkstealDomainProofs.remove_pool_loop_ok,
  `WorkstealDomainProofs.remove_pool_rejects_not_found,
  `WorkstealDomainProofs.remove_pool_rejects_busy,
  `WorkstealDomainProofs.is_well_formed_sound,
  `WorkstealDomainProofs.is_well_formed_nofail,
  `WorkstealDomainProofs.is_well_formed_spec,
  `WorkstealDomainProofs.add_pool_rejects_ill_formed,
  `WorkstealDomainProofs.has_lease_not_below_loop_false,
  `WorkstealDomainProofs.release_worker_slot_ok,
  `WorkstealDomainProofs.escalate_task_ok,
  `WorkstealDomainProofs.complete_escalated_task_nofail,
  `WorkstealDomainProofs.complete_escalated_task_ok,
  `WorkstealDomainProofs.complete_escalated_task_accepts,
  `WorkstealDomainProofs.remove_from_all_local_deques_nofail,
  `WorkstealDomainProofs.transition_task_to_merged_escalated,
  `WorkstealDomainProofs.transition_task_to_merge_queue_escalated,
  `WorkstealDomainProofs.escalated_ignores_merge_queue_merged,
  `WorkstealDomainProofs.escalated_ignores_merge_queue_entered,
  `WorkstealDomainProofs.requeue_runnable_task_core,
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

/-- 定数を定義したモジュール名（現在のファイルで定義された定数は `none`）。 -/
def moduleOf (env : Environment) (n : Name) : Option Name :=
  (env.getModuleIdxFor? n).bind fun idx => env.header.moduleNames[idx.toNat]?

/-- 指定モジュールで定義された起点を列挙する。`skipInsts` は抽出モデルにだけ使い、derive 由来の
トレイト実装（`.Insts.`）と Aeneas が生成した公理宣言そのものを起点から外す（到達すれば検出される）。
証明モジュールでは何も外さず、公理宣言は起点に含めて即座に違反とする。 -/
def roots (env : Environment) (accept : Name → Bool) (skipInsts : Bool) : Array Name := Id.run do
  let mut out := #[]
  for (n, ci) in env.constants.toList do
    match moduleOf env n with
    | some m =>
      if accept m then
        let isAxiom := match ci with
          | .axiomInfo _ => true
          | _ => false
        if !(skipInsts && (isInstsName n || isAxiom)) then
          out := out.push n
    | none => pure ()
  return out

def audit (label : String) (rs : Array Name) (minRoots : Nat) : CommandElabM Unit := do
  let env ← getEnv
  let (_, st) := (rs.forM fun r => visit env r r).run {}
  if rs.size < minRoots then
    logError m!"[{label}] 監査対象が {rs.size} 件しかありません（下限 {minRoots} 件）。空振りの可能性があります。"
  if st.found.isEmpty then
    logInfo m!"[{label}] {rs.size} 件の起点から推移的にたどった公理は標準 3 公理のみです。"
  else
    for (ax, root) in st.found do
      logError m!"[{label}] 非標準公理 {ax} に {root} から到達しました。"

/-- 推移的な未解釈公理参照 0 の検査（抽出モデル、モジュールごとに下限を検査）。 -/
elab "#audit_model_axioms" : command => do
  let env ← getEnv
  for (m, minRoots) in modelModules do
    audit s!"model:{m}" (roots env (· == m) true) minRoots

/-- 証明の公理限定と必須定理の存在検査。必須定理は Lean 自身の `collectAxioms`（`#print axioms` と同じ走査）でも
検査し、独自の走査と突き合わせる。証明モジュールで定義された定数は、名前空間・`private`・名前に関係なく
すべて起点とする。 -/
elab "#audit_proof_axioms" : command => do
  let env ← getEnv
  for n in requiredTheorems do
    match env.find? n with
    | some (.thmInfo _) => pure ()
    | some _ =>
      -- 同名の `def` などへの置き換えで必須定理の検査をすり抜けないよう、定理宣言であることを要求する。
      logError m!"[proofs] 必須定理 {n} が定理（theorem）として宣言されていません。"
      continue
    | none =>
      logError m!"[proofs] 必須定理 {n} が存在しません。"
      continue
    let axs ← liftCoreM (Lean.collectAxioms n)
    let bad := axs.filter (fun a => !allowedAxioms.contains a)
    if bad.isEmpty then
      logInfo (s!"[print-axioms] {n} depends on axioms: {axs.toList}" : String)
    else
      logError m!"[print-axioms] {n} は非標準公理 {bad.toList} に依存しています。"
  let isProofModule := fun (m : Name) => proofModulePrefixes.any (·.isPrefixOf m)
  audit "proofs" (roots env isProofModule false) requiredTheorems.length

/-- ディスク上の `.lean` ファイルをモジュール名へ写す（`Foo/Bar.lean` → `Foo.Bar`）。 -/
def moduleNameOfPath (path : System.FilePath) : Name :=
  let comps := (path.withExtension "").components.filter (fun c => c != "." && c != "")
  comps.foldl (fun acc c => Name.str acc c) Name.anonymous

/-- 証明ディレクトリ配下のディスク上の全 `.lean` ファイル（とルートファイル）が、監査対象の環境に
import されていることを検査する。ルートから import されないファイルは監査を素通りするため、fail-closed で落とす。 -/
elab "#audit_module_coverage" : command => do
  let env ← getEnv
  let imported : NameSet := env.header.moduleNames.foldl (fun acc m => acc.insert m) {}
  let mut checked : Nat := 0
  let mut missing : Nat := 0
  for root in proofModulePrefixes do
    let rootFile : System.FilePath := s!"{root}.lean"
    let dir : System.FilePath := root.toString
    unless (← rootFile.pathExists) && (← dir.isDir) do
      logError m!"[modules] {rootFile} または {dir}/ が見つかりません（カレントディレクトリが lean-aeneas ではない可能性）。"
      continue
    let files ← dir.walkDir
    let leanFiles := (files.filter (·.extension == some "lean")).push rootFile
    for f in leanFiles do
      checked := checked + 1
      let m := moduleNameOfPath f
      unless imported.contains m do
        missing := missing + 1
        logError m!"[modules] {f}（モジュール {m}）がルートから import されておらず、監査対象外です。"
  if checked == 0 then
    logError m!"[modules] 証明ファイルが 1 件も見つかりません。"
  else if missing == 0 then
    logInfo m!"[modules] 証明ファイル {checked} 件がすべて監査対象の環境に含まれています。"
  else
    logError m!"[modules] 証明ファイル {checked} 件のうち {missing} 件が監査対象外です。"

end AxiomAudit

#audit_module_coverage
#audit_model_axioms
#audit_proof_axioms

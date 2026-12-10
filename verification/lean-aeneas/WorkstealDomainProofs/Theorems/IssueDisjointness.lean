import WorkstealDomainProofs.Theorems.Observation

/-! 定理 6 `issue_disjointness_preserved`：異なるアクティブなタスクの `linked_issues` は交わらない（`REQ-WS-034`）。

保存側は公開 27 遷移について示す（`ok` で返ったステップについての部分正当性。到達可能状態での主張は
`issue_disjointness_reachable`）。
拒否側は、新規投入と GitHub 観測（新規作成・既存タスク）について、衝突があれば必ず `Err IssueAlreadyOwned`
（既存タスクでは古い観測・Completed・適用不能のときの無視を含む）を返し、プールを変更しないことを示す（全正当性）。
拒否はプールへの `push` より前に決まり、途中の `Task::new`・正規化は失敗しない（`Spec/Total.lean`）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 定理 6（保存）：公開 27 遷移は Issue 排他性を保つ。 -/
theorem issue_disjointness_preserved {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (hs : Step p e p' e') : IssueDisjoint p' :=
  (wellFormed_step h hs).issue_disjoint


theorem has_duplicate_false {p : repo_pool.RepoPool} {k : task_key.TaskKey} (hnew : findKey p.tasks.val k = none)
    {b : Bool} (hb : pool_queries.has_duplicate_task_key p k = ok b) : b = false := by
  have := spec_of_eq_ok (has_duplicate_task_key_spec p k) hb
  simpa [hnew] using this

/-- 定理 6（拒否・投入）：既存のアクティブなタスクと Issue を共有する投入は、必ず `Err IssueAlreadyOwned` を返し、
プールを変更しない（全正当性）。 -/
theorem issue_disjointness_rejects_enqueue (pool : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch)
    (k : task_key.TaskKey) (l : alloc.vec.Vec issue_number.IssueNumber) (par b pri)
    (h : WellFormed pool e) (hnew : findKey pool.tasks.val k = none)
    (hconf : IssueConflictWith pool (rawIssues l) none) :
    task_ops.enqueue_task pool k l par b pri ⦃ r p' => r = .Err .IssueAlreadyOwned ∧ p' = pool ⦄ := by
  unfold task_ops.enqueue_task
  step with has_duplicate_task_key_spec as ⟨dup, hdup⟩
  simp only [hnew, Option.isSome_none] at hdup
  subst hdup
  simp only [Bool.false_eq_true, ↓reduceIte]
  step with task_new_spec as ⟨t, htk, hls, hlm, hbs, hbd, hln, hpn, hst⟩
  have hL : SortedNodup (nv (alloc.vec.Vec.deref t.linked_issues).val) := by rw [vec_deref_val]; exact hls
  have hc : IssueConflictWith pool (nv (alloc.vec.Vec.deref t.linked_issues).val) none := by
    rw [vec_deref_val]
    exact issueConflictWith_mono hconf (rawIssues_sub (w := t.linked_issues) (by
      intro x; rw [hlm x]; simp [vec_deref_val]))
  step with issue_conflict_true_spec h _ hL none hc as ⟨b1, hb1⟩
  simp [hb1]

/-- 定理 6（拒否・観測の新規作成）：既存のアクティブなタスクと Issue を共有する新規作成は、必ず
`Err IssueAlreadyOwned` を返し、プールを変更しない（全正当性）。 -/
theorem issue_disjointness_rejects_observation_new (pool : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch)
    (k : task_key.TaskKey) (obs : github_observation.GitHubObservation) (rp g now)
    (h : WellFormed pool e) (hkey : obs.task_key = none) (hnew : findKey pool.tasks.val k = none)
    (hconf : IssueConflictWith pool (rawIssues obs.linked_issues) none) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' => r = .Err .IssueAlreadyOwned ∧ p' = pool ⦄ := by
  unfold merge_queue.apply_github_observation
  simp only [hkey]
  step with has_duplicate_task_key_spec as ⟨dup, hdup⟩
  simp only [hnew, Option.isSome_none] at hdup
  subst hdup
  simp only [Bool.false_eq_true, ↓reduceIte]
  split <;> simp only [bind_ok, Aeneas.Std.uncurry_apply_pair] <;>
  · step with task_new_spec as ⟨t, htk, hls, hlm, hbs, hbd, hln, hpn, hst⟩
    have hL : SortedNodup (nv (alloc.vec.Vec.deref t.linked_issues).val) := by rw [vec_deref_val]; exact hls
    have hc : IssueConflictWith pool (nv (alloc.vec.Vec.deref t.linked_issues).val) none := by
      rw [vec_deref_val]
      exact issueConflictWith_mono hconf (rawIssues_sub (w := t.linked_issues) (by
        intro x; rw [hlm x]; simp [vec_deref_val]))
    step with issue_conflict_true_spec h _ hL none hc as ⟨b1, hb1⟩
    simp [hb1]

/-- 定理 6（拒否・観測の既存タスク）：古い観測・Completed・適用不能のときは無視（`IgnoredOutcome`）し、それ以外は
必ず `Err IssueAlreadyOwned` を返す。どちらでもプールを変更しない（全正当性）。 -/
theorem issue_disjointness_rejects_observation_existing (pool : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch)
    (k ek : task_key.TaskKey) (j : Nat) (obs : github_observation.GitHubObservation) (rp g now)
    (h : WellFormed pool e) (hkey : obs.task_key = some ek) (hj : findKey pool.tasks.val ek = some j)
    (hconf : IssueConflictWith pool (rawIssues obs.linked_issues) (some j)) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' =>
      p' = pool ∧ (r = .Err .IssueAlreadyOwned ∨ IgnoredOutcome ek r) ⦄ := by
  obtain ⟨hjl, hjk⟩ := findKey_some hj
  refine apply_github_observation_existing hkey hj (fun idx hidx => ?_)
  subst hidx
  have hign : ∀ r p', p' = pool ∧ IgnoredOutcome pool.tasks.val[idx.val].key r →
      p' = pool ∧ (r = .Err .IssueAlreadyOwned ∨ IgnoredOutcome ek r) :=
    fun r p' hr => ⟨hr.1, Or.inr (hjk ▸ hr.2)⟩
  observation_ignore_prefix hign
  obtain ⟨ci, ct, hcit, hcign, hcact, x, hx0, hxt⟩ := hconf
  have hne : obs.linked_issues.val.length ≠ 0 := by
    intro hz
    simp [rawIssues, List.eq_nil_of_length_eq_zero hz] at hx0
  step as ⟨b3, hb3⟩
  simp only [hb3, hne, ↓reduceIte]
  step with normalize_issue_list_spec as ⟨nl, hnls, hnlm⟩
  have hsub := rawIssues_sub (v := obs.linked_issues) (w := nl) (by intro y; rw [hnlm y]; simp [vec_deref_val])
  have hnle : nl.val.length ≠ 0 := by
    intro hz
    have := hsub x hx0
    rw [List.eq_nil_of_length_eq_zero hz] at this
    simp [nv] at this
  step as ⟨b4, hb4⟩
  simp only [hb4, hnle, ↓reduceIte]
  have hL : SortedNodup (nv (alloc.vec.Vec.deref nl).val) := by rw [vec_deref_val]; exact hnls
  have hc : IssueConflictWith pool (nv (alloc.vec.Vec.deref nl).val) ((some idx).map (·.val)) := by
    rw [vec_deref_val]
    exact ⟨ci, ct, hcit, by simpa using hcign, hcact, x, hsub x hx0, hxt⟩
  step with issue_conflict_true_spec h _ hL (some idx) hc as ⟨b5, hb5⟩
  simp [hb5]

end WorkstealDomainProofs

import WorkstealDomainProofs.Theorems.IssueDisjointness

/-! 定理 7 `pr_uniqueness_preserved`：異なるアクティブなタスクは同じ PR を持たない（`REQ-WS-034`）。

拒否側：別のアクティブなタスクが保持する PR への紐付けは `PrAlreadyLinked` で拒否し、プールを変更しない
（`link_pr_to_task` と GitHub 観測の新規作成・既存タスクの読み取り専用の検査フェーズ）。保存側は 24 の基本遷移に
ついて示す（複合 3 遷移を含む到達可能性は #22）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- `link_pr_to_task` は、対象タスク以外のアクティブなタスクが既に持つ PR の紐付けを拒否する。 -/
theorem pr_uniqueness_rejects_link (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (pr : pr_number.PrNumber) (j : Nat) (hj : findKey pool.tasks.val k = some j)
    (hconf : ∃ i t, pool.tasks.val[i]? = some t ∧ i ≠ j ∧ isActive t.state = true ∧ t.pr_number = some pr) :
    task_ops.link_pr_to_task pool k pr ⦃ r p' => r = .Err .PrAlreadyLinked ∧ p' = pool ⦄ := by
  obtain ⟨i, t, ht, hij, hact, hpr⟩ := hconf
  unfold task_ops.link_pr_to_task
  step as ⟨o, ho⟩
  cases o with
  | none => simp [hj] at ho
  | some idx =>
    have hidx : idx.val = j := by simpa [hj] using ho
    step as ⟨b, hb⟩
    have hb' : b = true := by
      rw [hb]
      exact prConflictFrom_of_mem pr _ _ 0 i t ht (by simp [hidx]; omega) hact hpr
    simp [hb']

/-- 定理 7（保存）：24 の基本遷移は PR 一意性を保つ。 -/
theorem pr_uniqueness_preserved {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (hs : BasicStep p e p' e') : PrUnique p' :=
  (wellFormed_basicStep h hs).pr_unique

/-- 定理 7（受理側）：`link_pr_to_task` が成功した後も `WellFormed`（PR 一意性を含む）が成り立つ。 -/
theorem pr_uniqueness_accepts_link {pool p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {pr : pr_number.PrNumber} {r} (h : WellFormed pool e)
    (hx : task_ops.link_pr_to_task pool k pr = ok (r, p')) : WellFormed p' e :=
  wf_link_pr_to_task h hx

/-- 定理 7（拒否・観測の新規作成）：別のアクティブなタスクが持つ PR を伴う新規作成は、成功しても
`IssueAlreadyOwned`（先に走る Issue 検査）か `PrAlreadyLinked` で、プールを変えない。 -/
theorem pr_uniqueness_rejects_observation_new {pool p' : repo_pool.RepoPool}
    {k : task_key.TaskKey} {obs : github_observation.GitHubObservation} {rp g now r} {pr : pr_number.PrNumber}
    (hkey : obs.task_key = none) (hnew : findKey pool.tasks.val k = none)
    (hpr : obs.pr_number = some pr) (hconf : PrConflictWith pool pr none)
    (hx : merge_queue.apply_github_observation pool k obs rp g now = ok (r, p')) :
    (r = .Err .IssueAlreadyOwned ∨ r = .Err .PrAlreadyLinked) ∧ p' = pool := by
  unfold merge_queue.apply_github_observation at hx
  simp only [hkey] at hx
  pstep hx as dup hdup
  have hdf := has_duplicate_false hnew hdup
  subst hdf
  simp only [Bool.false_eq_true, ↓reduceIte] at hx
  pstep hx as ⟨o, base⟩ hob
  pstep hx as t ht
  pstep hx as b1 hb1
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    exact ⟨Or.inl hx.1.symm, hx.2.symm⟩
  simp only [hpr] at hx
  pstep hx as b2 hb2
  have hbt := pr_conflict_true (ign := none) (by simpa using hconf) hb2
  subst hbt
  simp only [↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
  exact ⟨Or.inr hx.1.symm, hx.2.symm⟩

/-- 定理 7（拒否・観測の既存タスク）：古い観測・Completed・適用不能のときは無視、それ以外は
`IssueAlreadyOwned` か `PrAlreadyLinked`。どちらでもプールは変わらない。 -/
theorem pr_uniqueness_rejects_observation_existing {pool p' : repo_pool.RepoPool}
    {k ek : task_key.TaskKey} {j : Nat} {obs : github_observation.GitHubObservation}
    {rp g now r} {pr : pr_number.PrNumber} (hkey : obs.task_key = some ek) (hj : findKey pool.tasks.val ek = some j)
    (hpr : obs.pr_number = some pr) (hconf : PrConflictWith pool pr (some j))
    (hx : merge_queue.apply_github_observation pool k obs rp g now = ok (r, p')) :
    p' = pool ∧ (r = .Err .IssueAlreadyOwned ∨ r = .Err .PrAlreadyLinked ∨ IgnoredOutcome ek r) := by
  obtain ⟨hjl, hjk⟩ := findKey_some hj
  unfold merge_queue.apply_github_observation at hx
  simp only [hkey] at hx
  pstep hx as o ho
  have ho' := spec_of_eq_ok (find_task_index_spec pool ek) ho
  cases o with
  | none => simp [hj] at ho'
  | some idx =>
    simp only [Option.map_some, hj, Option.some.injEq] at ho'
    subst ho'
    simp only at hx
    unfold merge_queue.apply_observation_to_existing at hx
    pidx hx as hi
    have ign_close : ∀ {out o1}, transition_outcome.TransitionOutcome.empty = ok out →
        transition_outcome.TransitionOutcome.push_event out
          (domain_event.DomainEvent.ObservationIgnored (some pool.tasks.val[idx.val].key)) = ok o1 →
        IgnoredOutcome ek (.Ok o1) := by
      intro out o1 hout ho1
      have := ignored_outcome_of hout ho1
      rwa [hjk] at this
    have hpc : ∀ {b}, pool_queries.has_active_pr_conflict pool pr (some idx) = ok b → b = true :=
      fun hb => pr_conflict_true (by simpa using hconf) hb
    pstep hx as b hb
    split at hx
    · pstep hx as out hout; pstep hx as o1 ho1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      exact ⟨rfl, Or.inr (Or.inr (ign_close hout ho1))⟩
    pstep hx as b1 hb1
    split at hx
    · pstep hx as out hout; pstep hx as o1 ho1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      exact ⟨rfl, Or.inr (Or.inr (ign_close hout ho1))⟩
    pstep hx as b2 hb2
    split at hx
    · pstep hx as out hout; pstep hx as o1 ho1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      exact ⟨rfl, Or.inr (Or.inr (ign_close hout ho1))⟩
    pstep hx as b3 hb3
    pstep hx as nl hnl
    pstep hx as b4 hb4
    split at hx
    · simp only [hpr] at hx
      pstep hx as b6 hb6
      have := hpc hb6
      subst this
      simp only [↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
      exact ⟨hx.2.symm, Or.inr (Or.inl hx.1.symm)⟩
    · pstep hx as b5 hb5
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        exact ⟨hx.2.symm, Or.inl hx.1.symm⟩
      · simp only [hpr] at hx
        pstep hx as b6 hb6
        have := hpc hb6
        subst this
        simp only [↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
        exact ⟨hx.2.symm, Or.inr (Or.inl hx.1.symm)⟩

end WorkstealDomainProofs

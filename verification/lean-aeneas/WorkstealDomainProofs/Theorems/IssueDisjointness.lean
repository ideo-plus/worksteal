import WorkstealDomainProofs.Theorems.Common

/-! 定理 6 `issue_disjointness_preserved`：異なるアクティブなタスクの `linked_issues` は交わらない（`REQ-WS-034`）。

保存側は 24 の基本遷移について示す（複合 3 遷移を含む到達可能性は #22）。拒否側は、新規投入と GitHub 観測
（新規作成・既存タスク）の読み取り専用の検査フェーズについて、成功した結果がプールを変えないことを示す。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 定理 6（保存）：24 の基本遷移は Issue 排他性を保つ。 -/
theorem issue_disjointness_preserved {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (hs : BasicStep p e p' e') : IssueDisjoint p' :=
  (wellFormed_basicStep h hs).issue_disjoint

theorem issueConflictWith_mono {p : repo_pool.RepoPool} {l l' : List Nat} {ign : Option Nat}
    (hc : IssueConflictWith p l ign) (hsub : ∀ x ∈ l, x ∈ l') : IssueConflictWith p l' ign := by
  obtain ⟨i, t, hit, hign, hact, x, hx, hxt⟩ := hc
  exact ⟨i, t, hit, hign, hact, x, hsub x hx, hxt⟩

theorem rawIssues_sub {v w : alloc.vec.Vec issue_number.IssueNumber} (hm : ∀ x, x ∈ w.val ↔ x ∈ v.val) :
    ∀ x ∈ rawIssues v, x ∈ nv w.val := by
  intro x hx
  obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
  exact List.mem_map.mpr ⟨y, (hm y).mpr hy, rfl⟩

theorem has_duplicate_false {p : repo_pool.RepoPool} {k : task_key.TaskKey} (hnew : findKey p.tasks.val k = none)
    {b : Bool} (hb : pool_queries.has_duplicate_task_key p k = ok b) : b = false := by
  unfold pool_queries.has_duplicate_task_key at hb
  pstep hb as o ho
  have ho' := spec_of_eq_ok (find_task_index_spec p k) ho
  cases o with
  | none => simp only [ok_eq_ok_iff] at hb; rw [← hb]; rfl
  | some j => simp [hnew] at ho'

/-- 定理 6（拒否・投入）：既存のアクティブなタスクと Issue を共有する投入は、成功しても `IssueAlreadyOwned` で、
プールを変えない。 -/
theorem issue_disjointness_rejects_enqueue {pool p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {l : alloc.vec.Vec issue_number.IssueNumber} {par b pri r}
    (h : WellFormed pool e) (hnew : findKey pool.tasks.val k = none)
    (hconf : IssueConflictWith pool (rawIssues l) none)
    (hx : task_ops.enqueue_task pool k l par b pri = ok (r, p')) :
    r = .Err .IssueAlreadyOwned ∧ p' = pool := by
  unfold task_ops.enqueue_task at hx
  pstep hx as dup hdup
  have hdf := has_duplicate_false hnew hdup
  subst hdf
  simp only [Bool.false_eq_true, ↓reduceIte] at hx
  pstep hx as t ht
  obtain ⟨-, hls, hlm, -⟩ := task_new_ok ht
  pstep hx as b1 hb1
  have hbt := issue_conflict_true h _ (by simpa [vec_deref_val, nv_eq_issuesN] using hls) none
    (issueConflictWith_mono hconf (by simpa [vec_deref_val] using rawIssues_sub (w := t.linked_issues) (by
      intro x; rw [hlm x]; simp [vec_deref_val]))) hb1
  subst hbt
  simp only [↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
  exact ⟨hx.1.symm, hx.2.symm⟩

/-- 定理 6（拒否・観測の新規作成）。 -/
theorem issue_disjointness_rejects_observation_new {pool p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {obs : github_observation.GitHubObservation} {rp g now r}
    (h : WellFormed pool e) (hkey : obs.task_key = none) (hnew : findKey pool.tasks.val k = none)
    (hconf : IssueConflictWith pool (rawIssues obs.linked_issues) none)
    (hx : merge_queue.apply_github_observation pool k obs rp g now = ok (r, p')) :
    r = .Err .IssueAlreadyOwned ∧ p' = pool := by
  unfold merge_queue.apply_github_observation at hx
  simp only [hkey] at hx
  pstep hx as dup hdup
  have hdf := has_duplicate_false hnew hdup
  subst hdf
  simp only [Bool.false_eq_true, ↓reduceIte] at hx
  pstep hx as ⟨o, base⟩ hob
  pstep hx as t ht
  obtain ⟨-, hls, hlm, -⟩ := task_new_ok ht
  pstep hx as b1 hb1
  have hbt := issue_conflict_true h _ (by simpa [vec_deref_val, nv_eq_issuesN] using hls) none
    (issueConflictWith_mono hconf (by simpa [vec_deref_val] using rawIssues_sub (w := t.linked_issues) (by
      intro x; rw [hlm x]; simp [vec_deref_val]))) hb1
  subst hbt
  simp only [↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
  exact ⟨hx.1.symm, hx.2.symm⟩

/-- 定理 6（拒否・観測の既存タスク）：古い観測・Completed・適用不能のときは無視、それ以外は `IssueAlreadyOwned`。
どちらでもプールは変わらない。 -/
theorem issue_disjointness_rejects_observation_existing {pool p' : repo_pool.RepoPool}
    {e : fencing_epoch.FencingEpoch} {k ek : task_key.TaskKey} {j : Nat} {obs : github_observation.GitHubObservation}
    {rp g now r} (h : WellFormed pool e) (hkey : obs.task_key = some ek) (hj : findKey pool.tasks.val ek = some j)
    (hconf : IssueConflictWith pool (rawIssues obs.linked_issues) (some j))
    (hx : merge_queue.apply_github_observation pool k obs rp g now = ok (r, p')) :
    p' = pool ∧ (r = .Err .IssueAlreadyOwned ∨ IgnoredOutcome ek r) := by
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
    pstep hx as b hb
    split at hx
    · pstep hx as out hout; pstep hx as o1 ho1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      exact ⟨rfl, Or.inr (ign_close hout ho1)⟩
    pstep hx as b1 hb1
    split at hx
    · pstep hx as out hout; pstep hx as o1 ho1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      exact ⟨rfl, Or.inr (ign_close hout ho1)⟩
    pstep hx as b2 hb2
    split at hx
    · pstep hx as out hout; pstep hx as o1 ho1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      exact ⟨rfl, Or.inr (ign_close hout ho1)⟩
    obtain ⟨ci, ct, hcit, hcign, hcact, x, hx0, hxt⟩ := hconf
    have hne : obs.linked_issues.val ≠ [] := by
      intro he; simp [rawIssues, he] at hx0
    pstep hx as b3 hb3
    simp only [alloc.vec.Vec.is_empty, ok_eq_ok_iff] at hb3
    subst hb3
    pstep hx as nl hnl
    have hb3f : ¬ (obs.linked_issues.val.length = 0) := by simpa using hne
    simp only [hb3f, decide_false, Bool.false_eq_true, ↓reduceIte] at hnl
    obtain ⟨hnls, hnlm⟩ := normalize_issue_list_ok _ hnl
    have hsub := rawIssues_sub (v := obs.linked_issues) (w := nl) (by intro y; rw [hnlm y]; simp [vec_deref_val])
    pstep hx as b4 hb4
    simp only [alloc.vec.Vec.is_empty, ok_eq_ok_iff] at hb4
    subst hb4
    have hnle : ¬ (nl.val.length = 0) := by
      intro hz
      have := hsub x hx0
      rw [List.eq_nil_of_length_eq_zero hz] at this
      simp [nv] at this
    simp only [hnle, decide_false, Bool.false_eq_true, ↓reduceIte] at hx
    pstep hx as b5 hb5
    have hbt := issue_conflict_true h _ (by simpa [vec_deref_val] using hnls) (some idx)
      ⟨ci, ct, hcit, by simpa using hcign, hcact, x, by simpa [vec_deref_val] using hsub x hx0, hxt⟩ hb5
    subst hbt
    simp only [↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
    exact ⟨hx.2.symm, Or.inl hx.1.symm⟩

end WorkstealDomainProofs

import WorkstealDomainProofs.Theorems.Common
import WorkstealDomainProofs.Spec.Total

/-! 拒否定理（全正当性）のための共通部品。

- 重複検査・`Task.new`・Issue 衝突検査・PR 衝突検査の全正当性 Spec（`*_spec`）
- Issue 衝突検査の健全性（真を返したなら衝突がある、`has_active_issue_conflict_sound`）
- GitHub 観測の既存タスク経路：入口（`find_task_index`）の還元と、無視 3 分岐（古い観測・Completed・
  適用不能）を閉じる共通の手順 `observation_ignore_prefix`。#22 の `apply_github_observation` の保存証明でも使う。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem has_duplicate_task_key_spec (p : repo_pool.RepoPool) (k : task_key.TaskKey) :
    pool_queries.has_duplicate_task_key p k ⦃ b => b = (findKey p.tasks.val k).isSome ⦄ := by
  unfold pool_queries.has_duplicate_task_key
  step with find_task_index_spec as ⟨o, ho⟩
  cases o <;> cases h : findKey p.tasks.val k <;> simp_all

/-- `Task::new` の全正当性：必ず成功し、正規化済みの Issue 列・自己依存なし・未割当・PR なしのタスクを返す。 -/
theorem task_new_spec (key raw_l par raw_b pri) :
    task.Task.new key raw_l par raw_b pri ⦃ t =>
      t.key = key ∧ SortedNodup (issuesN t.linked_issues) ∧ (∀ x, x ∈ t.linked_issues.val ↔ x ∈ raw_l.val) ∧
      SortedNodup (issuesN t.blocked_by_issues) ∧
      (issuesN t.blocked_by_issues).Disjoint (issuesN t.linked_issues) ∧
      t.active_lease = none ∧ t.pr_number = none ∧ (t.state = .Queued ∨ t.state = .Blocked) ⦄ :=
  spec_of_nofail_ok (task_new_nofail key raw_l par raw_b pri) (fun _ ht => task_new_ok ht)

/-- Issue 衝突検査の全正当性（完全性）：衝突があれば必ず真を返す。 -/
theorem issue_conflict_true_spec {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e)
    (L : Slice issue_number.IssueNumber) (hL : SortedNodup (nv L.val)) (ign : Option Usize)
    (hc : IssueConflictWith p (nv L.val) (ign.map (·.val))) :
    pool_queries.has_active_issue_conflict p L ign ⦃ b => b = true ⦄ :=
  spec_of_nofail_ok (has_active_issue_conflict_nofail p L ign) (fun _ hb => issue_conflict_true h L hL ign hc hb)

theorem has_common_issue_loop_true (a b : Slice issue_number.IssueNumber) (i j : Usize)
    (hx : issue_set.has_common_issue_loop a b i j = ok true) :
    ∃ x, x ∈ nv (a.val.drop i.val) ∧ x ∈ nv (b.val.drop j.val) := by
  unfold issue_set.has_common_issue_loop at hx
  dsimp only at hx
  split at hx
  · split at hx
    · rw [bind_tc_eq_ok] at hx
      obtain ⟨xa, hxa, hx⟩ := hx
      obtain ⟨hi, rfl⟩ := slice_index_eq_ok hxa
      pstep hx as va hva
      rw [bind_tc_eq_ok] at hx
      obtain ⟨xb, hxb, hx⟩ := hx
      obtain ⟨hj, rfl⟩ := slice_index_eq_ok hxb
      pstep hx as vb hvb
      have e1 := issue_get_eq hva
      have e2 := issue_get_eq hvb
      subst e1 e2
      split at hx
      · rename_i heq
        refine ⟨a.val[i.val].val, ?_, ?_⟩
        · rw [drop_cons_nv hi]; exact List.mem_cons_self
        · rw [drop_cons_nv hj, u64_eq_iff.mp heq]; exact List.mem_cons_self
      · split at hx
        · pstep hx as i3 hi3
          have hi3' := usize_add_one_eq_ok hi3
          obtain ⟨x, hxa, hxb⟩ := has_common_issue_loop_true a b i3 j hx
          rw [hi3'] at hxa
          exact ⟨x, by rw [drop_cons_nv hi]; exact List.mem_cons_of_mem _ hxa, hxb⟩
        · pstep hx as j3 hj3
          have hj3' := usize_add_one_eq_ok hj3
          obtain ⟨x, hxa, hxb⟩ := has_common_issue_loop_true a b i j3 hx
          rw [hj3'] at hxb
          exact ⟨x, hxa, by rw [drop_cons_nv hj]; exact List.mem_cons_of_mem _ hxb⟩
    · simp at hx
  · simp at hx
termination_by (a.val.length - i.val) + (b.val.length - j.val)
decreasing_by all_goals scalar_tac

theorem has_active_issue_conflict_loop_true (p : repo_pool.RepoPool) (L : Slice issue_number.IssueNumber)
    (ign : Option Usize) (i : Usize) (hx : pool_queries.has_active_issue_conflict_loop p L ign i = ok true) :
    IssueConflictWith p (nv L.val) (ign.map (·.val)) := by
  unfold pool_queries.has_active_issue_conflict_loop at hx
  dsimp only at hx
  split at hx
  · pstep hx as skip hskip
    split at hx
    · pstep hx as i2 hi2
      have hi2' := usize_add_one_eq_ok hi2
      exact has_active_issue_conflict_loop_true p L ign i2 hx
    · rename_i hsk
      pidx hx as hi
      pstep hx as b hb
      have hb' := spec_of_eq_ok (is_active_spec _) hb
      split at hx
      · rename_i hbt
        pstep hx as b1 hb1
        split at hx
        · rename_i hb1t
          subst hb1t
          obtain ⟨x, hxa, hxb⟩ := has_common_issue_loop_true _ _ 0#usize 0#usize hb1
          simp only [vec_deref_val] at hxa hxb
          refine ⟨i.val, p.tasks.val[i.val], List.getElem?_eq_getElem hi, ?_, by rw [← hb']; exact hbt, x, hxb,
            by simpa [nv_eq_issuesN] using hxa⟩
          cases ign with
          | none => simp
          | some idx =>
            simp only [ok_eq_ok_iff] at hskip
            subst hskip
            simpa using hsk
        · pstep hx as i2 hi2
          have hi2' := usize_add_one_eq_ok hi2
          exact has_active_issue_conflict_loop_true p L ign i2 hx
      · pstep hx as i2 hi2
        have hi2' := usize_add_one_eq_ok hi2
        exact has_active_issue_conflict_loop_true p L ign i2 hx
  · simp at hx
termination_by p.tasks.val.length - i.val
decreasing_by all_goals scalar_tac

/-- Issue 衝突検査の健全性：真を返したなら、無視位置以外に共通要素を持つアクティブなタスクがある。 -/
theorem has_active_issue_conflict_sound {p : repo_pool.RepoPool} {L : Slice issue_number.IssueNumber}
    {ign : Option Usize} (hx : pool_queries.has_active_issue_conflict p L ign = ok true) :
    IssueConflictWith p (nv L.val) (ign.map (·.val)) := by
  unfold pool_queries.has_active_issue_conflict at hx
  pstep hx as em hem
  split at hx
  · simp at hx
  · exact has_active_issue_conflict_loop_true p L ign 0#usize hx

/-- Issue 衝突がなければ、Issue 衝突検査は必ず偽を返す。 -/
theorem issue_conflict_false_spec (p : repo_pool.RepoPool) (L : Slice issue_number.IssueNumber) (ign : Option Usize)
    (hnoi : ¬ IssueConflictWith p (nv L.val) (ign.map (·.val))) :
    pool_queries.has_active_issue_conflict p L ign ⦃ b => b = false ⦄ :=
  spec_of_nofail_ok (has_active_issue_conflict_nofail p L ign) (fun b hb => by
    cases b with
    | false => rfl
    | true => exact absurd (has_active_issue_conflict_sound hb) hnoi)

/-- PR 衝突検査の全正当性（完全性）：衝突があれば必ず真を返す。 -/
theorem pr_conflict_true_spec {p : repo_pool.RepoPool} {pr : pr_number.PrNumber} {ign : Option Usize}
    (hc : PrConflictWith p pr (ign.map (·.val))) :
    pool_queries.has_active_pr_conflict p pr ign ⦃ b => b = true ⦄ :=
  spec_of_nofail_ok (by
    have := has_active_pr_conflict_spec p pr ign
    exact WP.spec_mono this (fun _ _ => trivial)) (fun _ hb => pr_conflict_true hc hb)

theorem issueConflictWith_mono {p : repo_pool.RepoPool} {l l' : List Nat} {ign : Option Nat}
    (hc : IssueConflictWith p l ign) (hsub : ∀ x ∈ l, x ∈ l') : IssueConflictWith p l' ign := by
  obtain ⟨i, t, hit, hign, hact, x, hx, hxt⟩ := hc
  exact ⟨i, t, hit, hign, hact, x, hsub x hx, hxt⟩

theorem rawIssues_sub {v w : alloc.vec.Vec issue_number.IssueNumber} (hm : ∀ x, x ∈ w.val ↔ x ∈ v.val) :
    ∀ x ∈ rawIssues v, x ∈ nv w.val := by
  intro x hx
  obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
  exact List.mem_map.mpr ⟨y, (hm y).mpr hy, rfl⟩

/-- 既存タスクへの観測の入口：`find_task_index` で見つけた位置の `apply_observation_to_existing` に還元する。 -/
theorem apply_github_observation_existing {pool : repo_pool.RepoPool} {k ek : task_key.TaskKey} {j : Nat}
    {obs : github_observation.GitHubObservation} {rp g now}
    {P : core.result.Result transition_outcome.TransitionOutcome domain_error.DomainError → repo_pool.RepoPool → Prop}
    (hkey : obs.task_key = some ek) (hj : findKey pool.tasks.val ek = some j)
    (hrest : ∀ idx : Usize, idx.val = j →
      merge_queue.apply_observation_to_existing pool idx obs rp g now ⦃ r p' => P r p' ⦄) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' => P r p' ⦄ := by
  unfold merge_queue.apply_github_observation
  simp only [hkey]
  step with find_task_index_spec as ⟨o, ho⟩
  cases o with
  | none => simp [hj] at ho
  | some idx => exact hrest idx (by simpa [hj] using ho)

/-- 無視の結果（空の結果へ `ObservationIgnored` を 1 件積む）。 -/
theorem ignored_spec (key : task_key.TaskKey) (pool : repo_pool.RepoPool) :
    (do
      let outcome ← transition_outcome.TransitionOutcome.empty
      let outcome1 ← transition_outcome.TransitionOutcome.push_event outcome
        (domain_event.DomainEvent.ObservationIgnored (some key))
      ok (core.result.Result.Ok outcome1, pool)) ⦃ r p' => p' = pool ∧ IgnoredOutcome key r ⦄ := by
  simp only [transition_outcome.TransitionOutcome.empty, bind_ok]
  step with push_event_spec as ⟨o1, he, hf⟩
  exact ⟨o1, rfl, by simpa using he, by rw [hf]; simp⟩

end WorkstealDomainProofs

/-- 既存タスク経路の前半：位置のタスクを読み、古い観測・Completed・適用不能の 3 分岐を `ignored_spec` で閉じ、
残りの目標（Issue・PR 検査以降）だけを残す。`hign` は「プール不変かつ無視の結果なら結論が成り立つ」ことの証明。 -/
macro "observation_ignore_prefix " hign:term:max : tactic =>
  `(tactic| (
    unfold merge_queue.apply_observation_to_existing
    step as ⟨t, ht⟩
    subst ht
    step with WorkstealDomainProofs.is_stale_observation_nofail as ⟨b⟩
    split
    · exact WP.spec_mono (WorkstealDomainProofs.ignored_spec _ _)
        (fun x hx => by obtain ⟨r, p'⟩ := x; simp only [WP.uncurry'_pair] at hx ⊢; exact $hign r p' hx)
    simp only [WorkstealDomainProofs.taskState_eq_eq, bind_ok]
    split
    · exact WP.spec_mono (WorkstealDomainProofs.ignored_spec _ _)
        (fun x hx => by obtain ⟨r, p'⟩ := x; simp only [WP.uncurry'_pair] at hx ⊢; exact $hign r p' hx)
    step with WorkstealDomainProofs.is_lifecycle_inapplicable_nofail as ⟨b2⟩
    split
    · exact WP.spec_mono (WorkstealDomainProofs.ignored_spec _ _)
        (fun x hx => by obtain ⟨r, p'⟩ := x; simp only [WP.uncurry'_pair] at hx ⊢; exact $hign r p' hx)))

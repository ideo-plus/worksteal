import WorkstealDomainProofs.Spec.Normalize

/-! 拒否経路で通る部品の全正当性（`*_spec`）。

拒否定理は「必ず `Err` を返す」ことまで示すため、経路上の部品が失敗しないこと（`fail` に至らないこと）が要る。
ここで使う `Vec.push` は、`normalize_issue_list`・`filter_internal_blockers` が作る新しいベクタへのものだけで、
その長さは入力スライスの長さ以下（したがって `Usize.max` 以下）に抑えられる。失敗しないこと（`⦃ _ => True ⦄`）を
ループごとに示し、値の性質は成功時の仕様（`*_ok`）から `spec_of_nofail_ok` で合成する。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem ok_of_spec {α : Type} {m : Result α} {P : α → Prop} (h : m ⦃ P ⦄) : ∃ x, m = ok x ∧ P x := by
  cases m with
  | ret r => exact ⟨r, rfl, by simpa using h⟩
  | vis i k => simp at h
  | div => simp at h

/-- 失敗しないことと、成功時の性質から、全正当性を得る。 -/
theorem spec_of_nofail_ok {α : Type} {m : Result α} {P : α → Prop} (hnf : m ⦃ _ => True ⦄)
    (hok : ∀ x, m = ok x → P x) : m ⦃ P ⦄ := by
  obtain ⟨x, hx, -⟩ := ok_of_spec hnf
  rw [hx]
  simpa using hok x hx

theorem norm_inner_nofail (s : alloc.vec.Vec issue_number.IssueNumber) (val : issue_number.IssueNumber) (j : Usize)
    (hj : j.val < s.val.length) :
    issue_set.normalize_issue_list_loop0_loop0 s val j ⦃ s' j' => s'.val.length = s.val.length ∧ j'.val ≤ j.val ⦄ := by
  unfold issue_set.normalize_issue_list_loop0_loop0
  simp only [issue_number.IssueNumber.get]
  split
  · step as ⟨i, hi⟩
    step as ⟨x, hx⟩
    split
    · step as ⟨y, hy⟩
      step as ⟨z, back, hz, hback⟩
      step with norm_inner_nofail as ⟨s', j', h1, h2⟩
      · scalar_tac
      · constructor
        · simp_all [alloc.vec.Vec.set_val_eq]
        · scalar_tac
    · simp
  · simp
termination_by j.val
decreasing_by scalar_decr_tac

theorem norm_outer_nofail (issues : Slice issue_number.IssueNumber) (sorted : alloc.vec.Vec issue_number.IssueNumber)
    (i : Usize) (hlen : sorted.val.length = i.val) :
    issue_set.normalize_issue_list_loop0 issues sorted i ⦃ _ => True ⦄ := by
  unfold issue_set.normalize_issue_list_loop0
  dsimp only
  split
  · step as ⟨v, hv⟩
    step as ⟨s1, hs1⟩
    step as ⟨j, hj⟩
    step with norm_inner_nofail as ⟨s2, j1, h1, h2⟩
    step as ⟨z, back, hz, hback⟩
    step as ⟨i3, hi3⟩
    step with norm_outer_nofail
    simp_all [alloc.vec.Vec.set_val_eq]
  · simp
termination_by issues.val.length - i.val
decreasing_by scalar_decr_tac

theorem norm_dedup_nofail (S d : alloc.vec.Vec issue_number.IssueNumber) (k : Usize) (hd : d.val.length ≤ k.val) :
    issue_set.normalize_issue_list_loop1 S d k ⦃ _ => True ⦄ := by
  unfold issue_set.normalize_issue_list_loop1
  dsimp only
  split
  · step as ⟨cur, hcur⟩
    simp only [alloc.vec.Vec.is_empty, bind_ok]
    split
    · step as ⟨d1, hd1⟩
      step as ⟨k1, hk1⟩
      step with norm_dedup_nofail
      simp_all
    · step as ⟨l1, hl1⟩
      step as ⟨x, hx⟩
      simp only [issueNumber_ne_eq, bind_ok]
      split
      · step as ⟨d1, hd1⟩
        step as ⟨k1, hk1⟩
        step with norm_dedup_nofail
        simp_all
      · step as ⟨k1, hk1⟩
        step with norm_dedup_nofail
  · simp
termination_by S.val.length - k.val
decreasing_by all_goals scalar_decr_tac

theorem normalize_issue_list_nofail (s : Slice issue_number.IssueNumber) :
    issue_set.normalize_issue_list s ⦃ _ => True ⦄ := by
  unfold issue_set.normalize_issue_list
  step with norm_outer_nofail as ⟨S⟩
  exact norm_dedup_nofail _ _ _ (by simp)

/-- 正規化の全正当性：必ず成功し、結果は狭義昇順で、要素は入力と同じ。 -/
theorem normalize_issue_list_spec (s : Slice issue_number.IssueNumber) :
    issue_set.normalize_issue_list s ⦃ out => SortedNodup (nv out.val) ∧ ∀ x, x ∈ out.val ↔ x ∈ s.val ⦄ :=
  spec_of_nofail_ok (normalize_issue_list_nofail s) (fun _ hx => normalize_issue_list_ok s hx)

theorem contains_issue_loop_nofail (s : Slice issue_number.IssueNumber) (t : issue_number.IssueNumber) (i : Usize) :
    issue_set.contains_issue_loop s t i ⦃ _ => True ⦄ := by
  unfold issue_set.contains_issue_loop
  simp only [issue_number.IssueNumber.get]
  split
  · step as ⟨v, hv⟩
    split
    · simp
    · split
      · simp
      · step as ⟨i3, hi3⟩
        exact contains_issue_loop_nofail s t i3
  · simp
termination_by s.val.length - i.val
decreasing_by scalar_decr_tac

theorem filter_internal_blockers_loop_nofail (nl nb ext : alloc.vec.Vec issue_number.IssueNumber) (i : Usize)
    (hext : ext.val.length ≤ i.val) :
    issue_set.filter_internal_blockers_loop nl nb ext i ⦃ _ => True ⦄ := by
  unfold issue_set.filter_internal_blockers_loop
  dsimp only
  split
  · step as ⟨cur, hcur⟩
    step with contains_issue_loop_nofail as ⟨b⟩
    split
    · step as ⟨i2, hi2⟩
      step with filter_internal_blockers_loop_nofail
    · step as ⟨e1, he1⟩
      step as ⟨i2, hi2⟩
      step with filter_internal_blockers_loop_nofail
      simp_all
  · simp
termination_by nb.val.length - i.val
decreasing_by all_goals scalar_decr_tac

theorem filter_internal_blockers_nofail (l b : Slice issue_number.IssueNumber) :
    issue_set.filter_internal_blockers l b ⦃ _ => True ⦄ := by
  unfold issue_set.filter_internal_blockers
  step with normalize_issue_list_nofail as ⟨nl⟩
  step with normalize_issue_list_nofail as ⟨nb⟩
  exact filter_internal_blockers_loop_nofail _ _ _ _ (by simp)

theorem task_new_nofail (key raw_l par raw_b pri) : task.Task.new key raw_l par raw_b pri ⦃ _ => True ⦄ := by
  unfold task.Task.new
  step with normalize_issue_list_nofail as ⟨lk⟩
  step with filter_internal_blockers_nofail as ⟨bl⟩
  step as ⟨be, hbe⟩
  split <;> simp [retry_tracker.RetryTracker.new, attempt_count.AttemptCount.zero]

theorem has_common_issue_loop_nofail (a b : Slice issue_number.IssueNumber) (i j : Usize) :
    issue_set.has_common_issue_loop a b i j ⦃ _ => True ⦄ := by
  unfold issue_set.has_common_issue_loop
  simp only [issue_number.IssueNumber.get]
  split
  · split
    · step as ⟨va, hva⟩
      step as ⟨vb, hvb⟩
      split
      · simp
      · split
        · step as ⟨i3, hi3⟩
          exact has_common_issue_loop_nofail a b i3 j
        · step as ⟨j3, hj3⟩
          exact has_common_issue_loop_nofail a b i j3
    · simp
  · simp
termination_by (a.val.length - i.val) + (b.val.length - j.val)
decreasing_by all_goals scalar_decr_tac

theorem has_active_issue_conflict_loop_nofail (p : repo_pool.RepoPool) (L : Slice issue_number.IssueNumber)
    (ign : Option Usize) (i : Usize) : pool_queries.has_active_issue_conflict_loop p L ign i ⦃ _ => True ⦄ := by
  unfold pool_queries.has_active_issue_conflict_loop
  dsimp only
  split
  · have rest : ∀ (i2 : Usize), i2.val = i.val + 1 →
        pool_queries.has_active_issue_conflict_loop p L ign i2 ⦃ _ => True ⦄ :=
      fun i2 _ => has_active_issue_conflict_loop_nofail p L ign i2
    have body : (do
        let t ← alloc.vec.Vec.index (core.slice.index.SliceIndexUsizeSlice task.Task) p.tasks i
        let b ← task.Task.is_active t
        if b then do
          let b1 ← issue_set.has_common_issue (alloc.vec.Vec.deref t.linked_issues) L
          if b1 then ok true else do
            let i2 ← i + 1#usize
            pool_queries.has_active_issue_conflict_loop p L ign i2
        else do
          let i2 ← i + 1#usize
          pool_queries.has_active_issue_conflict_loop p L ign i2) ⦃ _ => True ⦄ := by
      step as ⟨t, ht⟩
      step as ⟨b, hb⟩
      split
      · step with has_common_issue_loop_nofail as ⟨b1⟩
        split
        · simp
        · step as ⟨i2, hi2⟩
          exact rest i2 hi2
      · step as ⟨i2, hi2⟩
        exact rest i2 hi2
    cases ign with
    | none =>
      simpa using body
    | some idx =>
      simp only [bind_ok]
      split
      · step as ⟨i2, hi2⟩
        exact rest i2 hi2
      · exact body
  · simp
termination_by p.tasks.val.length - i.val
decreasing_by scalar_decr_tac

theorem has_active_issue_conflict_nofail (p : repo_pool.RepoPool) (L : Slice issue_number.IssueNumber)
    (ign : Option Usize) : pool_queries.has_active_issue_conflict p L ign ⦃ _ => True ⦄ := by
  unfold pool_queries.has_active_issue_conflict
  step as ⟨be, hbe⟩
  split
  · simp
  · exact has_active_issue_conflict_loop_nofail p L ign 0#usize

theorem ts_lt_nofail (a b : timestamp_secs.TimestampSecs) :
    core.cmp.PartialOrd.lt.trait_default timestamp_secs.TimestampSecs.Insts.CoreCmpPartialOrdTimestampSecs a b
      ⦃ _ => True ⦄ := by
  simp [core.cmp.PartialOrd.lt.trait_default, core.cmp.PartialOrd.lt.default, core.cmp.PartialOrd.lt_body,
    timestamp_secs.TimestampSecs.Insts.CoreCmpPartialOrdTimestampSecs.partial_cmp,
    timestamp_secs.TimestampSecs.Insts.CoreCmpOrd.cmp]

theorem is_same_second_regression_nofail (t : task.Task) (s : observed_github_state.ObservedGitHubState) :
    merge_queue.is_same_second_regression t s ⦃ _ => True ⦄ := by
  unfold merge_queue.is_same_second_regression merge_queue.task_monotonic_rank
    observed_github_state.ObservedGitHubState.monotonic_rank
  repeat' (first | split | step | simp)

set_option maxHeartbeats 4000000 in
/-- 古い観測の判定は失敗しない（比較と分岐だけ）。 -/
theorem is_stale_observation_nofail (t : task.Task) (o : github_observation.GitHubObservation) :
    merge_queue.is_stale_observation t o ⦃ _ => True ⦄ := by
  unfold merge_queue.is_stale_observation
    observation_source.ObservationSource.Insts.CoreCmpPartialEqObservationSource.eq
    timestamp_secs.TimestampSecs.Insts.CoreCmpPartialEqTimestampSecs.eq pr_number.PrNumber.get
  repeat' (first | exact is_same_second_regression_nofail _ _ | split | (step with ts_lt_nofail) | step | simp)

theorem is_lifecycle_inapplicable_nofail (t : task.Task) (o : observed_github_state.ObservedGitHubState) :
    merge_queue.is_lifecycle_inapplicable t o ⦃ _ => True ⦄ := by
  unfold merge_queue.is_lifecycle_inapplicable
  repeat' (first | split | simp [taskState_ne_eq, taskState_eq_eq])

end WorkstealDomainProofs

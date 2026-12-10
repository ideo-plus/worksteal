import WorkstealDomainProofs.Theorems.PoisonPill

/-! 定理 5 の公開入口 `apply_github_observation`（既存タスクへの `Ejected` 観測、部分正当性）。

既存タスクへの観測は、メタデータ更新 → 依存同期 → 主状態の適用 → 依存同期の順に進む。メタデータ更新と依存同期は
主状態・試行回数・キーを変えず（`InMergeQueue` / `Escalated` のタスクでは状態も変えない）、`Ejected` 観測の主状態の
適用は、無視するか `apply_ejection_to_task` を呼ぶかのどちらかである。したがって、観測の後にタスクが
`InMergeQueue` を離れていれば脱落が適用されており、上限到達なら `Escalated` と `NotifyLieutenant` が得られる。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 主状態・試行回数・キーが元の位置 `i` のタスクと同じ。 -/
abbrev Keeps (p : repo_pool.RepoPool) (i : Nat) (hi : i < p.tasks.val.length) (y : task.Task) : Prop :=
  y.state = p.tasks.val[i].state ∧ y.retry = p.tasks.val[i].retry ∧ y.key = p.tasks.val[i].key

theorem keeps_self (p : repo_pool.RepoPool) (i : Nat) (hi : i < p.tasks.val.length) :
    Keeps p i hi p.tasks.val[i] := ⟨rfl, rfl, rfl⟩

/-- `Keeps` に加えて、観測が PR を持たなければ PR も元の位置 `i` のタスクと同じ。 -/
abbrev KeepsPr (obs : github_observation.GitHubObservation) (p : repo_pool.RepoPool) (i : Nat)
    (hi : i < p.tasks.val.length) (y : task.Task) : Prop :=
  Keeps p i hi y ∧ (obs.pr_number = none → y.pr_number = p.tasks.val[i].pr_number)

theorem keepsPr_self (obs : github_observation.GitHubObservation) (p : repo_pool.RepoPool) (i : Nat)
    (hi : i < p.tasks.val.length) : KeepsPr obs p i hi p.tasks.val[i] := ⟨keeps_self p i hi, fun _ => rfl⟩

theorem promote_tasks_eq (p : repo_pool.RepoPool) (i : Usize) {p'}
    (hx : pool_queries.promote_local_recovery_to_global p i = ok p') : p'.tasks = p.tasks := by
  unfold pool_queries.promote_local_recovery_to_global at hx
  pstep hx as t ht
  pstep hx as pt hpt
  pstep hx as b hb
  split at hx
  · simp only [ok_eq_ok_iff] at hx; subst hx; rfl
  · pstep hx as b1 hb1
    split at hx
    · pstep hx as p1 hp1
      have hc := (remove_from_all_local_deques_eq p t.key hp1).1
      pstep hx as t1 ht1
      pstep hx as b2 hb2
      split at hx
      · pstep hx as g hg
        simp only [ok_eq_ok_iff] at hx; subst hx; exact hc
      · simp only [ok_eq_ok_iff] at hx; subst hx; exact hc
    · simp only [ok_eq_ok_iff] at hx; subst hx; rfl

/-- メタデータ更新は、位置 `i` のタスクの主状態・試行回数・キーを変えない。観測が PR を持たなければ PR も変えない。 -/
theorem update_existing_task_metadata_keeps {p p1 : repo_pool.RepoPool} {i : Usize}
    {obs : github_observation.GitHubObservation} {nl : alloc.vec.Vec issue_number.IssueNumber} {out out1}
    (hx : merge_queue.update_existing_task_metadata p i obs nl out = ok (p1, out1)) :
    ∃ hi : i.val < p.tasks.val.length, ∃ y, p1.tasks = p.tasks.set i y ∧ KeepsPr obs p i.val hi y := by
  unfold merge_queue.update_existing_task_metadata at hx
  pidx hx as hi
  refine ⟨hi, ?_⟩
  pstep hx as b hb
  pstep hx as v hv
  obtain ⟨y0, rfl, hy0⟩ : ∃ y, v = p.tasks.set i y ∧ KeepsPr obs p i.val hi y := by
    split at hv
    · pall hv
      subst hv
      exact ⟨_, rfl, keepsPr_self obs p i.val hi⟩
    · simp only [ok_eq_ok_iff] at hv
      subst hv
      exact ⟨_, (vec_set_self _ _ hi).symm, keepsPr_self obs p i.val hi⟩
  pmut hx
  pstep hx as t2 ht2
  unfold merge_queue.record_observation_order at ht2
  simp only [ok_eq_ok_iff] at ht2
  subst ht2
  pstep hx as b1 hb1
  pstep hx as v1 hv1
  obtain ⟨y1, rfl, hy1⟩ : ∃ y, v1 = p.tasks.set i y ∧ KeepsPr obs p i.val hi y := by
    split at hv1
    · simp only [ok_eq_ok_iff] at hv1
      subst hv1
      exact ⟨_, rfl, hy0⟩
    · pmut hv1
      pidx hv1 as hi4
      pstep hv1 as pr hpr'
      pmut hv1
      simp only [ok_eq_ok_iff] at hv1
      subst hv1
      exact ⟨_, rfl, hy0⟩
  pstep hx as v2 hv2
  obtain ⟨y2, rfl, hy2⟩ : ∃ y, v2 = p.tasks.set i y ∧ KeepsPr obs p i.val hi y := by
    split at hv2
    · pmut hv2
      simp only [ok_eq_ok_iff] at hv2
      subst hv2
      exact ⟨_, rfl, hy1⟩
    · simp only [ok_eq_ok_iff] at hv2
      subst hv2
      exact ⟨_, rfl, hy1⟩
  pstep hx as ⟨v3, o1⟩ hv3
  obtain ⟨y3, rfl, hy3⟩ : ∃ y, v3 = p.tasks.set i y ∧ KeepsPr obs p i.val hi y := by
    split at hv3
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv3
      obtain ⟨rfl, -⟩ := hv3
      exact ⟨_, rfl, hy2⟩
    · rename_i pr0 hpr0
      have hsome : obs.pr_number ≠ none := by rw [hpr0]; exact Option.some_ne_none pr0
      pidx hv3 as hi3
      pstep hv3 as b3 hb3
      pstep hv3 as ⟨v4, o2⟩ hv4
      obtain ⟨y4, rfl, hy4⟩ : ∃ y, v4 = p.tasks.set i y ∧ KeepsPr obs p i.val hi y := by
        split at hv4
        · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv4
          obtain ⟨rfl, -⟩ := hv4
          exact ⟨_, rfl, hy2⟩
        · pmut hv4
          pstep hv4 as o3 ho3
          simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv4
          obtain ⟨rfl, -⟩ := hv4
          exact ⟨_, rfl, hy2.1, fun hn => absurd hn hsome⟩
      pmut hv3
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv3
      obtain ⟨rfl, -⟩ := hv3
      exact ⟨_, rfl, hy4⟩
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, -⟩ := hx
    exact ⟨_, rfl, hy3⟩
  · pidx hx as hi5
    pstep hx as b3 hb3
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, -⟩ := hx
      exact ⟨_, rfl, hy3⟩
    · pstep hx as b4 hb4
      split at hx
      · pmut hx
        pidx hx as hi6
        pstep hx as pt hpt
        pstep hx as o2 ho2
        pstep hx as pool1 hp1
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨rfl, -⟩ := hx
        exact ⟨_, promote_tasks_eq _ _ hp1, hy3⟩
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨rfl, -⟩ := hx
        exact ⟨_, rfl, hy3⟩

/-- `InMergeQueue` / `Escalated` のタスクについて、依存同期は主状態・試行回数・キーと出力の副作用を変えない。 -/
theorem sync_task_blocked_state_keeps {p p1 : repo_pool.RepoPool} {i : Usize}
    {obs : github_observation.GitHubObservation} {out out1}
    (hx : merge_queue.sync_task_blocked_state p i obs out = ok (p1, out1)) (hi : i.val < p.tasks.val.length)
    (hst : p.tasks.val[i.val].state = .InMergeQueue ∨ p.tasks.val[i.val].state = .Escalated) :
    (∃ y, p1.tasks = p.tasks.set i y ∧ Keeps p i.val hi y ∧ y.pr_number = p.tasks.val[i.val].pr_number) ∧
      out1.effects = out.effects := by
  unfold merge_queue.sync_task_blocked_state at hx
  pidx hx as hi0
  pstep hx as b hb
  have hbf : b = false := by
    rcases hst with h | h <;> rw [h] at hb <;> simpa using hb.symm
  subst hbf
  simp only [Bool.false_eq_true, ↓reduceIte] at hx
  pstep hx as nb hnb
  pmut hx
  pidx hx as hi2
  pstep hx as b1 hb1
  rcases hst with h | h
  · have hb1t : b1 = true := by
      rw [h] at hb1; simpa using hb1.symm
    subst hb1t
    simp only [↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl⟩ := hx
    exact ⟨⟨_, rfl, ⟨h ▸ rfl, rfl, rfl⟩, rfl⟩, rfl⟩
  · have hb1f : b1 = false := by
      rw [h] at hb1; simpa using hb1.symm
    subst hb1f
    simp only [Bool.false_eq_true, ↓reduceIte] at hx
    pstep hx as b2 hb2
    have hb2f : b2 = false := by
      simp only [taskState_eq_eq, ok_eq_ok_iff] at hb2
      rw [h] at hb2; simpa using hb2.symm
    subst hb2f
    simp only [Bool.false_eq_true, ↓reduceIte] at hx
    pstep hx as b3 hb3
    have hb3f : b3 = false := by
      simp only [taskState_eq_eq, ok_eq_ok_iff] at hb3
      rw [h] at hb3; simpa using hb3.symm
    subst hb3f
    simp only [Bool.false_eq_true, ↓reduceIte, ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl⟩ := hx
    exact ⟨⟨_, rfl, ⟨rfl, rfl, rfl⟩, rfl⟩, rfl⟩

/-- `Ejected` 観測の主状態の適用は、プールを変えずに無視するか、`InMergeQueue` で PR を持つタスクに
`apply_ejection_to_task` を適用する。いずれも `Ok ()` を返す。 -/
theorem apply_observed_state_ejected {p p3 : repo_pool.RepoPool} {i : Usize}
    {obs : github_observation.GitHubObservation} {reason} (hobs : obs.observed_state = .Ejected reason)
    {rp g now out r out3} (hx : merge_queue.apply_observed_state p i obs rp g now out = ok (r, p3, out3)) :
    r = .Ok () ∧ (p3 = p ∨ ∃ hi : i.val < p.tasks.val.length, p.tasks.val[i.val].state = .InMergeQueue ∧
      ∃ pr, p.tasks.val[i.val].pr_number = some pr ∧
        merge_queue.apply_ejection_to_task p i pr reason rp now out = ok (p3, out3)) := by
  unfold merge_queue.apply_observed_state at hx
  pidx hx as hi
  simp only [hobs] at hx
  pstep hx as b hb
  split at hx
  · rename_i hbt
    have hst : p.tasks.val[i.val].state = .InMergeQueue := by
      rw [taskState_eq_eq, ok_eq_ok_iff] at hb
      subst hb
      simpa using hbt
    split at hx
    · pfinish hx
      obtain ⟨rfl, rfl, -⟩ := hx
      exact ⟨rfl, Or.inl rfl⟩
    · rename_i pr hpr
      pstep hx as ⟨q1, o1⟩ hq1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl, rfl⟩ := hx
      exact ⟨rfl, Or.inr ⟨hi, hst, pr, hpr, hq1⟩⟩
  · pfinish hx
    obtain ⟨rfl, rfl, -⟩ := hx
    exact ⟨rfl, Or.inl rfl⟩

/-- `Ejected` 観測の主状態の適用は、タスクが `InMergeQueue` で PR を持てば、必ずその PR で
`apply_ejection_to_task` を適用する（無視しない）。 -/
theorem apply_observed_state_ejected_fires {p p3 : repo_pool.RepoPool} {i : Usize}
    {obs : github_observation.GitHubObservation} {reason} (hobs : obs.observed_state = .Ejected reason)
    (hi : i.val < p.tasks.val.length) (hst : p.tasks.val[i.val].state = .InMergeQueue) {pr}
    (hpr : p.tasks.val[i.val].pr_number = some pr)
    {rp g now out r out3} (hx : merge_queue.apply_observed_state p i obs rp g now out = ok (r, p3, out3)) :
    merge_queue.apply_ejection_to_task p i pr reason rp now out = ok (p3, out3) := by
  unfold merge_queue.apply_observed_state at hx
  pidx hx as hi0
  simp only [hobs] at hx
  pstep hx as b hb
  rw [taskState_eq_eq, ok_eq_ok_iff, hst] at hb
  subst hb
  simp only [decide_true, ↓reduceIte] at hx
  split at hx
  · rename_i hnone
    rw [hpr] at hnone
    cases hnone
  · rename_i pr' hpr'
    rw [hpr, Option.some.injEq] at hpr'
    subst hpr'
    pstep hx as ⟨q1, o1⟩ hq1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, rfl⟩ := hx
    exact hq1

/-- 脱落の失敗遷移（部分正当性）：上限到達なら `Escalated` と `NotifyLieutenant`。 -/
theorem apply_ejection_escalated_ok {p p1 : repo_pool.RepoPool} {i : Usize} {pr reason}
    {rp : retry_policy.RetryPolicy} {now out out1} (hi : i.val < p.tasks.val.length)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[i.val].retry.attempts.val + 1))
    (hx : merge_queue.apply_ejection_to_task p i pr reason rp now out = ok (p1, out1)) :
    (∀ h : i.val < p1.tasks.val.length, p1.tasks.val[i.val].pr_number = p.tasks.val[i.val].pr_number) ∧
    (∃ h : i.val < p1.tasks.val.length, p1.tasks.val[i.val].state = .Escalated) ∧
    ∃ a : attempt_count.AttemptCount, a.val = min 255 (p.tasks.val[i.val].retry.attempts.val + 1) ∧
      domain_effect.DomainEffect.NotifyLieutenant p.tasks.val[i.val].key (some pr) (.PoisonPill a)
        (alloc.vec.Vec.new _) ∈ out1.effects.val := by
  unfold merge_queue.apply_ejection_to_task at hx
  pidx hx as hi0
  pmut hx
  pidx hx as hi1
  pstep hx as att hatt
  pmut hx
  pmut hx
  pstep hx as o1 ho1
  pstep hx as rl hrl
  pstep hx as b hb
  have hatt' := spec_of_eq_ok (saturating_increment_spec _) hatt
  have hrl' := spec_of_eq_ok (retry_policy_limit_spec rp) hrl
  have hb' := spec_of_eq_ok (reached_limit_spec att rl) hb
  have hbt : b = true := by
    rw [hb', hrl', decide_eq_true_eq]
    omega
  split at hx
  · pmut hx
    pmut hx
    pstep hx as o2 ho2
    pstep hx as o3 ho3
    pstep hx as o4 ho4
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl⟩ := hx
    refine ⟨fun _ => by simp [alloc.vec.Vec.set_val_eq],
      ⟨by simpa [alloc.vec.Vec.set_val_eq] using hi, by simp [alloc.vec.Vec.set_val_eq]⟩, att, ?_, ?_⟩
    · simpa [alloc.vec.Vec.set_val_eq] using hatt'
    · rw [(push_effect_ok ho4).1]
      simp
  · rename_i hbf
    exact absurd hbt hbf

/-- 既存タスクへの観測の後半（メタデータ更新 → 依存同期 → 主状態の適用 → 依存同期）で、`Ejected` 観測が
`InMergeQueue` のタスクを `InMergeQueue` から離したなら、上限到達で定理 5 の結論が成り立つ。 -/
theorem observation_tail_concl {p p1 p2 p3 p4 : repo_pool.RepoPool} {i : Usize}
    {obs : github_observation.GitHubObservation} {reason} (hobs : obs.observed_state = .Ejected reason)
    {nl out0 o1 o2 o3 o4 r3} {rp : retry_policy.RetryPolicy} {g now} (hi : i.val < p.tasks.val.length)
    (hst : p.tasks.val[i.val].state = .InMergeQueue)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[i.val].retry.attempts.val + 1))
    (h1 : merge_queue.update_existing_task_metadata p i obs nl out0 = ok (p1, o1))
    (h2 : merge_queue.sync_task_blocked_state p1 i obs o1 = ok (p2, o2))
    (h3 : merge_queue.apply_observed_state p2 i obs rp g now o2 = ok (r3, p3, o3))
    (h4 : merge_queue.sync_task_blocked_state p3 i obs o3 = ok (p4, o4))
    (hchg : ∀ h : i.val < p4.tasks.val.length, p4.tasks.val[i.val].state ≠ .InMergeQueue) :
    ∃ h : i.val < p4.tasks.val.length, p4.tasks.val[i.val].state = .Escalated ∧
      ∃ pr, p4.tasks.val[i.val].pr_number = some pr ∧
        ∃ a : attempt_count.AttemptCount, a.val = min 255 (p.tasks.val[i.val].retry.attempts.val + 1) ∧
          domain_effect.DomainEffect.NotifyLieutenant p.tasks.val[i.val].key (some pr) (.PoisonPill a)
            (alloc.vec.Vec.new _) ∈ o4.effects.val := by
  obtain ⟨hi0, y1, hp1, ⟨k1s, k1r, k1k⟩, -⟩ := update_existing_task_metadata_keeps h1
  have hi1 : i.val < p1.tasks.val.length := by rw [hp1]; simpa [alloc.vec.Vec.set_val_eq] using hi
  have e1 : p1.tasks.val[i.val] = y1 := by simp [hp1, alloc.vec.Vec.set_val_eq]
  obtain ⟨⟨y2, hp2, ⟨k2s, k2r, k2k⟩, -⟩, -⟩ :=
    sync_task_blocked_state_keeps h2 hi1 (Or.inl (by rw [e1, k1s, hst]))
  have hi2 : i.val < p2.tasks.val.length := by rw [hp2]; simpa [alloc.vec.Vec.set_val_eq] using hi1
  have e2 : p2.tasks.val[i.val] = y2 := by simp [hp2, alloc.vec.Vec.set_val_eq]
  have s2 : p2.tasks.val[i.val].state = .InMergeQueue := by rw [e2, k2s, e1, k1s, hst]
  have r2 : p2.tasks.val[i.val].retry = p.tasks.val[i.val].retry := by rw [e2, k2r, e1, k1r]
  have kk2 : p2.tasks.val[i.val].key = p.tasks.val[i.val].key := by rw [e2, k2k, e1, k1k]
  obtain ⟨-, hcase⟩ := apply_observed_state_ejected hobs h3
  rcases hcase with rfl | ⟨hi2', hst2', pr, hpr2, hej⟩
  · exfalso
    obtain ⟨⟨y4, hp4, ⟨k4s, -, -⟩, -⟩, -⟩ := sync_task_blocked_state_keeps h4 hi2 (Or.inl s2)
    have hi4 : i.val < p4.tasks.val.length := by rw [hp4]; simpa [alloc.vec.Vec.set_val_eq] using hi2
    apply hchg hi4
    have e4 : p4.tasks.val[i.val] = y4 := by simp [hp4, alloc.vec.Vec.set_val_eq]
    rw [e4, k4s, s2]
  · have hlim2 : rp.limit.val ≤ min 255 (p2.tasks.val[i.val].retry.attempts.val + 1) := by rw [r2]; exact hlim
    obtain ⟨hpr3, ⟨hi3, s3⟩, a, ha, hmem⟩ := apply_ejection_escalated_ok hi2 hlim2 hej
    obtain ⟨⟨y4, hp4, ⟨k4s, -, -⟩, k4p⟩, heff⟩ := sync_task_blocked_state_keeps h4 hi3 (Or.inr s3)
    have hi4 : i.val < p4.tasks.val.length := by rw [hp4]; simpa [alloc.vec.Vec.set_val_eq] using hi3
    have e4 : p4.tasks.val[i.val] = y4 := by simp [hp4, alloc.vec.Vec.set_val_eq]
    refine ⟨hi4, by rw [e4, k4s, s3], pr, by rw [e4, k4p, hpr3 hi3, hpr2], a, by rw [ha, r2], ?_⟩
    rw [heff, ← kk2]
    exact hmem

set_option maxHeartbeats 4000000 in
/-- 定理 5（公開入口 `apply_github_observation`、部分正当性）：既存の `InMergeQueue` のタスクへの `Ejected` 観測の後、
タスクが `InMergeQueue` を離れていて、失敗加算後の試行回数が上限に達していれば、観測は `Ok` を返し、タスクは
`Escalated` となり、遷移後のタスクの PR を載せた `NotifyLieutenant` が生成される。 -/
theorem poison_pill_escalated_observation {p p' : repo_pool.RepoPool} {k ek : task_key.TaskKey}
    {obs : github_observation.GitHubObservation} {reason} {rp : retry_policy.RetryPolicy} {g now r} {j : Nat}
    (hkey : obs.task_key = some ek) (hj : findKey p.tasks.val ek = some j) (hjl : j < p.tasks.val.length)
    (hobs : obs.observed_state = .Ejected reason) (hst : p.tasks.val[j].state = .InMergeQueue)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[j].retry.attempts.val + 1))
    (hx : merge_queue.apply_github_observation p k obs rp g now = ok (r, p'))
    (hchg : ∀ h : j < p'.tasks.val.length, p'.tasks.val[j].state ≠ .InMergeQueue) :
    ∃ o, r = .Ok o ∧ ∃ h : j < p'.tasks.val.length, p'.tasks.val[j].state = .Escalated ∧
      ∃ pr, p'.tasks.val[j].pr_number = some pr ∧
        ∃ a : attempt_count.AttemptCount, a.val = min 255 (p.tasks.val[j].retry.attempts.val + 1) ∧
          domain_effect.DomainEffect.NotifyLieutenant p.tasks.val[j].key (some pr) (.PoisonPill a)
            (alloc.vec.Vec.new _) ∈ o.effects.val := by
  unfold merge_queue.apply_github_observation at hx
  simp only [hkey] at hx
  pstep hx as o ho
  have ho' := spec_of_eq_ok (find_task_index_spec p ek) ho
  rw [hj] at ho'
  cases o with
  | none => simp at ho'
  | some idx =>
    simp only [Option.map_some, Option.some.injEq] at ho'
    subst ho'
    simp only at hx
    have unchanged : ∀ {q : repo_pool.RepoPool}, q = p → ∀ h : idx.val < q.tasks.val.length,
        q.tasks.val[idx.val].state = .InMergeQueue := by
      intro q hq _; subst hq; exact hst
    unfold merge_queue.apply_observation_to_existing at hx
    pidx hx as hi
    repeat' (first
      | (pfinish hx; obtain ⟨-, rfl⟩ := hx; exact absurd (unchanged rfl hjl) (hchg hjl))
      | (pstep hx as out0 hout0
         pstep hx as ⟨p1, o1⟩ h1
         pstep hx as ⟨p2, o2⟩ h2
         pstep hx as ⟨r3, p3, o3⟩ h3
         have hr3 := (apply_observed_state_ejected hobs h3).1
         pstep hx as cf hcf
         cases cf with
         | Continue v =>
           simp only at hx
           pstep hx as ⟨p4, o4⟩ h4
           simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
           obtain ⟨rfl, rfl⟩ := hx
           exact ⟨o4, rfl, observation_tail_concl hobs hjl hst hlim h1 h2 h3 h4 hchg⟩
         | Break v =>
           subst hr3
           simp [core.result.Result.Insts.CoreOpsTry.branch] at hcf)
      | (split at hx)
      | (pstep hx as xx hxx))

/-- 既存タスクへの観測の後半で、事前状態の条件だけから脱落の適用を導く：`InMergeQueue` で PR を持つタスクへの
PR なしの `Ejected` 観測は、タスクが保存している PR で `apply_ejection_to_task` に到達し、上限到達なら
`Escalated` と、その PR を載せた `NotifyLieutenant` になる。 -/
theorem observation_tail_fires {p p1 p2 p3 p4 : repo_pool.RepoPool} {i : Usize}
    {obs : github_observation.GitHubObservation} {reason} (hobs : obs.observed_state = .Ejected reason)
    {nl out0 o1 o2 o3 o4 r3} {rp : retry_policy.RetryPolicy} {g now} {pr} (hi : i.val < p.tasks.val.length)
    (hst : p.tasks.val[i.val].state = .InMergeQueue) (hpr : p.tasks.val[i.val].pr_number = some pr)
    (hopr : obs.pr_number = none)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[i.val].retry.attempts.val + 1))
    (h1 : merge_queue.update_existing_task_metadata p i obs nl out0 = ok (p1, o1))
    (h2 : merge_queue.sync_task_blocked_state p1 i obs o1 = ok (p2, o2))
    (h3 : merge_queue.apply_observed_state p2 i obs rp g now o2 = ok (r3, p3, o3))
    (h4 : merge_queue.sync_task_blocked_state p3 i obs o3 = ok (p4, o4)) :
    ∃ h : i.val < p4.tasks.val.length, p4.tasks.val[i.val].state = .Escalated ∧
      p4.tasks.val[i.val].pr_number = some pr ∧
        ∃ a : attempt_count.AttemptCount, a.val = min 255 (p.tasks.val[i.val].retry.attempts.val + 1) ∧
          domain_effect.DomainEffect.NotifyLieutenant p.tasks.val[i.val].key (some pr) (.PoisonPill a)
            (alloc.vec.Vec.new _) ∈ o4.effects.val := by
  obtain ⟨hi0, y1, hp1, ⟨k1s, k1r, k1k⟩, k1p⟩ := update_existing_task_metadata_keeps h1
  have hi1 : i.val < p1.tasks.val.length := by rw [hp1]; simpa [alloc.vec.Vec.set_val_eq] using hi
  have e1 : p1.tasks.val[i.val] = y1 := by simp [hp1, alloc.vec.Vec.set_val_eq]
  obtain ⟨⟨y2, hp2, ⟨k2s, k2r, k2k⟩, k2p⟩, -⟩ :=
    sync_task_blocked_state_keeps h2 hi1 (Or.inl (by rw [e1, k1s, hst]))
  have hi2 : i.val < p2.tasks.val.length := by rw [hp2]; simpa [alloc.vec.Vec.set_val_eq] using hi1
  have e2 : p2.tasks.val[i.val] = y2 := by simp [hp2, alloc.vec.Vec.set_val_eq]
  have s2 : p2.tasks.val[i.val].state = .InMergeQueue := by rw [e2, k2s, e1, k1s, hst]
  have r2 : p2.tasks.val[i.val].retry = p.tasks.val[i.val].retry := by rw [e2, k2r, e1, k1r]
  have kk2 : p2.tasks.val[i.val].key = p.tasks.val[i.val].key := by rw [e2, k2k, e1, k1k]
  have pr2 : p2.tasks.val[i.val].pr_number = some pr := by rw [e2, k2p, e1, k1p hopr, hpr]
  have hej := apply_observed_state_ejected_fires hobs hi2 s2 pr2 h3
  have hlim2 : rp.limit.val ≤ min 255 (p2.tasks.val[i.val].retry.attempts.val + 1) := by rw [r2]; exact hlim
  obtain ⟨hpr3, ⟨hi3, s3⟩, a, ha, hmem⟩ := apply_ejection_escalated_ok hi2 hlim2 hej
  obtain ⟨⟨y4, hp4, ⟨k4s, -, -⟩, k4p⟩, heff⟩ := sync_task_blocked_state_keeps h4 hi3 (Or.inr s3)
  have hi4 : i.val < p4.tasks.val.length := by rw [hp4]; simpa [alloc.vec.Vec.set_val_eq] using hi3
  have e4 : p4.tasks.val[i.val] = y4 := by simp [hp4, alloc.vec.Vec.set_val_eq]
  refine ⟨hi4, by rw [e4, k4s, s3], by rw [e4, k4p, hpr3 hi3, pr2], a, by rw [ha, r2], ?_⟩
  rw [heff, ← kk2]
  exact hmem

set_option maxHeartbeats 4000000 in
/-- 定理 5 の補（公開入口 `apply_github_observation`、部分正当性）：観測後の状態変化を仮定せず、事前状態の
条件から脱落の適用を導く。`InMergeQueue` で PR を持つタスクへの、古くない（`is_stale_observation` が偽）・
Issue なし・PR なしの `Ejected` 観測は、タスクが保存している PR で脱落を適用する。失敗加算後の試行回数が上限に
達していれば、観測は `Ok` を返し、タスクは `Escalated` となり、その PR を載せた `NotifyLieutenant` が生成される。
状態変化を既に知っている呼び出し側向けには `poison_pill_escalated_observation` を残す。 -/
theorem poison_pill_escalated_observation_fresh {p p' : repo_pool.RepoPool} {k ek : task_key.TaskKey}
    {obs : github_observation.GitHubObservation} {reason} {rp : retry_policy.RetryPolicy} {g now r} {j : Nat}
    {pr} (hkey : obs.task_key = some ek) (hj : findKey p.tasks.val ek = some j) (hjl : j < p.tasks.val.length)
    (hobs : obs.observed_state = .Ejected reason) (hst : p.tasks.val[j].state = .InMergeQueue)
    (hpr : p.tasks.val[j].pr_number = some pr) (hopr : obs.pr_number = none)
    (hlink : obs.linked_issues.val = [])
    (hfresh : merge_queue.is_stale_observation p.tasks.val[j] obs = ok false)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[j].retry.attempts.val + 1))
    (hx : merge_queue.apply_github_observation p k obs rp g now = ok (r, p')) :
    ∃ o, r = .Ok o ∧ ∃ h : j < p'.tasks.val.length, p'.tasks.val[j].state = .Escalated ∧
      p'.tasks.val[j].pr_number = some pr ∧
        ∃ a : attempt_count.AttemptCount, a.val = min 255 (p.tasks.val[j].retry.attempts.val + 1) ∧
          domain_effect.DomainEffect.NotifyLieutenant p.tasks.val[j].key (some pr) (.PoisonPill a)
            (alloc.vec.Vec.new _) ∈ o.effects.val := by
  unfold merge_queue.apply_github_observation at hx
  simp only [hkey] at hx
  pstep hx as o ho
  have ho' := spec_of_eq_ok (find_task_index_spec p ek) ho
  rw [hj] at ho'
  cases o with
  | none => simp at ho'
  | some idx =>
    simp only [Option.map_some, Option.some.injEq] at ho'
    subst ho'
    simp only at hx
    unfold merge_queue.apply_observation_to_existing at hx
    pidx hx as hi
    pstep hx as b0 hb0
    rw [hfresh, ok_eq_ok_iff] at hb0
    subst hb0
    simp only [Bool.false_eq_true, ↓reduceIte] at hx
    pstep hx as b1 hb1
    rw [taskState_eq_eq, ok_eq_ok_iff, hst] at hb1
    subst hb1
    simp only [reduceCtorEq, decide_false, Bool.false_eq_true, ↓reduceIte] at hx
    pstep hx as b2 hb2
    simp only [merge_queue.is_lifecycle_inapplicable, hobs, hst, taskState_ne_eq, ne_eq, not_true_eq_false,
      decide_false, ok_eq_ok_iff] at hb2
    subst hb2
    simp only [Bool.false_eq_true, ↓reduceIte] at hx
    simp only [alloc.vec.Vec.is_empty, bind_ok] at hx
    pstep hx as nl hnl
    have hlen : obs.linked_issues.length = 0 := by simp [alloc.vec.Vec.length, hlink]
    have hl : nl.length = 0 := by
      simp only [hlen, decide_true, ↓reduceIte, ok_eq_ok_iff] at hnl
      subst hnl
      rfl
    simp only [hl, decide_true, ↓reduceIte, hopr] at hx
    pstep hx as out0 hout0
    pstep hx as ⟨p1, o1⟩ h1
    pstep hx as ⟨p2, o2⟩ h2
    pstep hx as ⟨r3, p3, o3⟩ h3
    have hr3 := (apply_observed_state_ejected hobs h3).1
    pstep hx as cf hcf
    cases cf with
    | Continue v =>
      simp only at hx
      pstep hx as ⟨p4, o4⟩ h4
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, rfl⟩ := hx
      exact ⟨o4, rfl, observation_tail_fires hobs hjl hst hpr hopr hlim h1 h2 h3 h4⟩
    | Break v =>
      subst hr3
      simp [core.result.Result.Insts.CoreOpsTry.branch] at hcf

end WorkstealDomainProofs

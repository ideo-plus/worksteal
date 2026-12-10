import WorkstealDomainProofs.Theorems.Common
import WorkstealDomainProofs.Spec.Total

/-! 定理 5 `poison_pill_escalated` の残り経路（`REQ-WS-024`）。

- ハートビート側の失敗遷移 `fault_worker_and_release`：失敗加算後の試行回数が上限に達すると `Escalated` になり、
  `NotifyLieutenant`（タスク自身の PR を載せる）を生成する。`Spec/Outcome.lean` の `poison_pill_escalated`
  （Merge Queue 脱落側の `apply_ejection_to_task`）と対になる。`fault_worker_and_release` は上限判定の前に deque を
  `global_queue` へ移す（`push_unique`）。`global_queue` と担当スロットの deque の長さの和が `Usize.max` 未満という
  容量仮定の下では全正当性（`poison_pill_escalated_fault`）で、仮定なしでは `ok` で返ったときの主張（部分正当性、
  `poison_pill_escalated_fault_ok`）として示す。
- 公開入口 `on_merge_queue_ejected`：上限到達の経路はプールへ `push` しないので、全正当性で示す。
- 公開入口 `evaluate_heartbeat`：ハートビートで担当タスクのリースが失効した（遷移後にリースがない）とき、
  上限に達していれば `Escalated` になる（部分正当性）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem push_event_ok {o o' : transition_outcome.TransitionOutcome} {ev : domain_event.DomainEvent}
    (h : transition_outcome.TransitionOutcome.push_event o ev = ok o') :
    o'.events.val = o.events.val ++ [ev] ∧ o'.effects = o.effects := by
  unfold transition_outcome.TransitionOutcome.push_event at h
  pstep h as v hv
  simp only [ok_eq_ok_iff] at h
  subst h
  exact ⟨vec_push_eq_ok hv, rfl⟩

theorem push_effect_ok {o o' : transition_outcome.TransitionOutcome} {ef : domain_effect.DomainEffect}
    (h : transition_outcome.TransitionOutcome.push_effect o ef = ok o') :
    o'.effects.val = o.effects.val ++ [ef] ∧ o'.events = o.events := by
  unfold transition_outcome.TransitionOutcome.push_effect at h
  pstep h as v hv
  simp only [ok_eq_ok_iff] at h
  subst h
  exact ⟨vec_push_eq_ok hv, rfl⟩

/-- 定理 5 の結論：位置 `j` のタスクが `Escalated` になり、失敗加算後の試行回数を載せた `NotifyLieutenant` がある。 -/
def PoisonConcl (p p' : repo_pool.RepoPool) (j : Nat) (hj : j < p.tasks.val.length)
    (o : transition_outcome.TransitionOutcome) : Prop :=
  (∃ h : j < p'.tasks.val.length, p'.tasks.val[j].state = .Escalated) ∧
  ∃ a : attempt_count.AttemptCount, a.val = min 255 (p.tasks.val[j].retry.attempts.val + 1) ∧
    domain_effect.DomainEffect.NotifyLieutenant p.tasks.val[j].key p.tasks.val[j].pr_number (.PoisonPill a)
      (alloc.vec.Vec.new _) ∈ o.effects.val

/-- 定理 5（ハートビート側の失敗遷移、部分正当性）：失敗加算後の試行回数が上限に達すると、タスクは `Escalated`
となり、`NotifyLieutenant` が生成される。 -/
theorem poison_pill_escalated_fault_ok {p p' : repo_pool.RepoPool} {si ti : Usize} {l : lease.Lease}
    {rp : retry_policy.RetryPolicy} {now o} (hti : ti.val < p.tasks.val.length)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[ti.val].retry.attempts.val + 1))
    (hx : scheduling.fault_worker_and_release p si ti l rp now = ok (o, p')) : PoisonConcl p p' ti.val hti o := by
  unfold scheduling.fault_worker_and_release at hx
  pidx hx as hsi0
  pidx hx as hti0
  pmut hx
  pmut hx
  pstep hx as pool1 hp1
  obtain ⟨sl, gq, rfl, -⟩ := spill_local_deque_to_global_eq hp1
  pmut hx
  pstep hx as o0 ho0
  pstep hx as o1 ho1
  pstep hx as o2 ho2
  pidx hx as hti2
  pstep hx as att hatt
  pmut hx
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
    pstep hx as o3 ho3
    pstep hx as o4 ho4
    pidx hx as hti6
    pstep hx as o5 ho5
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl⟩ := hx
    refine ⟨⟨by simpa [alloc.vec.Vec.set_val_eq] using hti, by simp [alloc.vec.Vec.set_val_eq]⟩, att, ?_, ?_⟩
    · simpa [alloc.vec.Vec.set_val_eq] using hatt'
    · rw [(push_effect_ok ho5).1]
      simp
  · rename_i hbf
    exact absurd hbt hbf

/-- 失効の後に位置 `j` のタスクのリースがなければ、失効したのはそのタスクで、上限到達なら定理 5 の結論が成り立つ。 -/
theorem fault_concl {p p' : repo_pool.RepoPool} {si ti : Usize} {l : lease.Lease} {rp : retry_policy.RetryPolicy}
    {now o} (hsi : si.val < p.slots.val.length) (hti : ti.val < p.tasks.val.length)
    (hx : scheduling.fault_worker_and_release p si ti l rp now = ok (o, p')) {j : Nat} (hj : j < p.tasks.val.length)
    (hlj : p.tasks.val[j].active_lease.isSome)
    (hlost : ∀ hj' : j < p'.tasks.val.length, p'.tasks.val[j].active_lease = none)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[j].retry.attempts.val + 1)) : PoisonConcl p p' j hj o := by
  by_cases hij : ti.val = j
  · subst hij
    exact poison_pill_escalated_fault_ok hti hlim hx
  · exfalso
    obtain ⟨y, sl, gq, rfl, -⟩ := fault_worker_and_release_shape hsi hti hx
    have hj' : j < (p.tasks.set ti y).val.length := by simpa [alloc.vec.Vec.set_val_eq] using hj
    have := hlost hj'
    simp only [alloc.vec.Vec.set_val_eq, List.getElem_set, hij, ↓reduceIte] at this
    simp [this] at hlj

/-- リースの中身だけを変える更新の後も、各タスクがリースを持つかどうかは変わらない。 -/
theorem lease_kept_set {p : repo_pool.RepoPool} {ti : Usize} {x : task.Task} (hx : x.active_lease.isSome)
    {j : Nat} (hlj : p.tasks.val[j]?.bind (·.active_lease) |>.isSome)
    (hlost : ∀ hj' : j < (p.tasks.set ti x).val.length, (p.tasks.set ti x).val[j].active_lease = none) : False := by
  have hj : j < p.tasks.val.length := by
    by_contra hc
    simp [List.getElem?_eq_none (Nat.le_of_not_lt hc)] at hlj
  have hj' : j < (p.tasks.set ti x).val.length := by simpa [alloc.vec.Vec.set_val_eq] using hj
  have := hlost hj'
  simp only [alloc.vec.Vec.set_val_eq, List.getElem_set] at this
  split at this
  · simp [this] at hx
  · simp [List.getElem?_eq_getElem hj, this] at hlj

theorem grace_concl {p p' : repo_pool.RepoPool} {si ti : Usize} {l : lease.Lease} {hbp rp now o}
    (hsi : si.val < p.slots.val.length) (hti : ti.val < p.tasks.val.length)
    (hx : scheduling.evaluate_idle_or_completed_grace p si ti l hbp rp now = ok (o, p')) {j : Nat}
    (hj : j < p.tasks.val.length) (hlj : p.tasks.val[j].active_lease.isSome)
    (hlost : ∀ hj' : j < p'.tasks.val.length, p'.tasks.val[j].active_lease = none)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[j].retry.attempts.val + 1)) : PoisonConcl p p' j hj o := by
  unfold scheduling.evaluate_idle_or_completed_grace at hx
  split at hx
  · pall hx
    obtain ⟨-, rfl⟩ := hx
    exact (lease_kept_set (by simp) (by simp [List.getElem?_eq_getElem hj, hlj]) hlost).elim
  · pstep hx as b hb
    split at hx
    · exact fault_concl hsi hti hx hj hlj hlost hlim
    · pall hx
      obtain ⟨-, rfl⟩ := hx
      exact absurd (hlost hj) (Option.isSome_iff_ne_none.mp hlj)

set_option maxHeartbeats 1000000 in
/-- 定理 5（公開入口 `evaluate_heartbeat`、部分正当性）：ハートビートの評価で位置 `j` のタスクのリースが失効し、
失敗加算後の試行回数が上限に達したなら、タスクは `Escalated` となり、`NotifyLieutenant` が生成される。 -/
theorem poison_pill_escalated_heartbeat {p p' : repo_pool.RepoPool} {w sig hbp} {rp : retry_policy.RetryPolicy}
    {now r} (hx : scheduling.evaluate_heartbeat p w sig hbp rp now = ok (r, p')) {j : Nat}
    (hj : j < p.tasks.val.length) (hlj : p.tasks.val[j].active_lease.isSome)
    (hlost : ∀ hj' : j < p'.tasks.val.length, p'.tasks.val[j].active_lease = none)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[j].retry.attempts.val + 1)) :
    ∃ o, r = .Ok o ∧ PoisonConcl p p' j hj o := by
  unfold scheduling.evaluate_heartbeat at hx
  pstep hx as o ho
  obtain ⟨hs1, -⟩ := find_slot_index_ok _ _ ho
  cases o with
  | none =>
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx
    exact absurd (hlost hj) (Option.isSome_iff_ne_none.mp hlj)
  | some si =>
    obtain ⟨hsi, -⟩ := hs1 si rfl
    simp only at hx
    pidx hx as hsi0
    pstep hx as b hb
    split at hx
    swap
    · pall hx; obtain ⟨-, rfl⟩ := hx; exact absurd (hlost hj) (Option.isSome_iff_ne_none.mp hlj)
    split at hx
    · pall hx; obtain ⟨-, rfl⟩ := hx; exact absurd (hlost hj) (Option.isSome_iff_ne_none.mp hlj)
    rename_i k hk
    pstep hx as o1 ho1
    cases o1 with
    | none =>
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx
      exact absurd (hlost hj) (Option.isSome_iff_ne_none.mp hlj)
    | some ti =>
      simp only at hx
      pidx hx as hti
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx
        exact absurd (hlost hj) (Option.isSome_iff_ne_none.mp hlj)
      rename_i l hl
      repeat' (first
        | (pall hx; obtain ⟨-, rfl⟩ := hx; exact absurd (hlost hj) (Option.isSome_iff_ne_none.mp hlj))
        | (pstep hx as ⟨o2, p2⟩ hf; pall hx; obtain ⟨rfl, rfl⟩ := hx;
           exact ⟨o2, rfl, fault_concl hsi hti hf hj hlj hlost hlim⟩)
        | (pstep hx as ⟨o2, p2⟩ hf; pall hx; obtain ⟨rfl, rfl⟩ := hx;
           exact ⟨o2, rfl, grace_concl hsi hti hf hj hlj hlost hlim⟩)
        | (pall hx; obtain ⟨-, rfl⟩ := hx;
           exact (lease_kept_set (by simp) (by simp [List.getElem?_eq_getElem hj, hlj]) hlost).elim)
        | pstep hx as ⟨xa, xb⟩ hxx
        | split at hx)

/-- アクティブで PR が一致する最初のタスクの位置（参照仕様）。 -/
def findActiveByPr (l : List task.Task) (pr : pr_number.PrNumber) : Option Nat :=
  l.findIdx? fun t => isActive t.state && decide (t.pr_number = some pr)

theorem find_active_task_index_by_pr_loop_spec (pool : repo_pool.RepoPool) (pr : pr_number.PrNumber) (i : Usize) :
    pool_queries.find_active_task_index_by_pr_loop pool pr i ⦃ o =>
      o.map (·.val) = (findActiveByPr (pool.tasks.val.drop i.val) pr).map (i.val + ·) ⦄ := by
  unfold pool_queries.find_active_task_index_by_pr_loop
  by_cases hlt : i.val < pool.tasks.val.length
  · have hc : i < alloc.vec.Vec.len pool.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨t, ht⟩
    have hdrop : pool.tasks.val.drop i.val = t :: pool.tasks.val.drop (i.val + 1) := by
      rw [ht]; exact List.drop_eq_getElem_cons hlt
    step as ⟨b, hb⟩
    have hrest : ∀ (x : Option Usize),
        x.map (·.val) = (findActiveByPr (pool.tasks.val.drop (i.val + 1)) pr).map ((i.val + 1) + ·) →
        (isActive t.state && decide (t.pr_number = some pr)) = false →
        x.map (·.val) = (findActiveByPr (pool.tasks.val.drop i.val) pr).map (i.val + ·) := by
      intro x hx hf
      rw [hx, hdrop]
      simp only [findActiveByPr, List.findIdx?_cons, hf, Bool.false_eq_true, ↓reduceIte]
      cases List.findIdx? (fun t => isActive t.state && decide (t.pr_number = some pr))
        (List.drop (i.val + 1) pool.tasks.val) <;> simp
      omega
    split
    · step as ⟨b1, hb1⟩
      split
      · rename_i hb1t
        simp only [WP.spec_ok]
        rw [hdrop]
        simp [findActiveByPr, List.findIdx?_cons, ← hb, ← hb1, hb1t, ‹b = true›]
      · step as ⟨i2, hi2⟩
        step as ⟨o, ho⟩
        rw [hi2] at ho
        exact hrest o ho (by simp_all)
    · step as ⟨i2, hi2⟩
      step as ⟨o, ho⟩
      rw [hi2] at ho
      exact hrest o ho (by simp_all)
  · have hc : ¬ i < alloc.vec.Vec.len pool.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : pool.tasks.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this, findActiveByPr]
termination_by pool.tasks.val.length - i.val
decreasing_by all_goals scalar_decr_tac

@[step]
theorem find_active_task_index_by_pr_spec (pool : repo_pool.RepoPool) (pr : pr_number.PrNumber) :
    pool_queries.find_active_task_index_by_pr pool pr ⦃ o =>
      o.map (·.val) = findActiveByPr pool.tasks.val pr ⦄ := by
  unfold pool_queries.find_active_task_index_by_pr
  step with find_active_task_index_by_pr_loop_spec as ⟨o, ho⟩
  simpa using ho

/-- 定理 5（公開入口 `on_merge_queue_ejected`、全正当性）：PR `pr` を持つアクティブなタスク `j` が `InMergeQueue` で、
失敗加算後の試行回数が上限に達するなら、脱落観測の適用は必ず成功し、タスクは `Escalated` となり、
`NotifyLieutenant` が生成される。 -/
theorem poison_pill_escalated_on_ejected (pool : repo_pool.RepoPool) (pr : pr_number.PrNumber)
    (reason : ejection_reason.EjectionReason) (rp : retry_policy.RetryPolicy) (now : timestamp_secs.TimestampSecs)
    (j : Nat) (hj : findActiveByPr pool.tasks.val pr = some j) (hjl : j < pool.tasks.val.length)
    (hst : pool.tasks.val[j].state = .InMergeQueue)
    (hlim : rp.limit.val ≤ min 255 (pool.tasks.val[j].retry.attempts.val + 1)) :
    merge_queue.on_merge_queue_ejected pool pr reason rp now ⦃ r p' =>
      ∃ o, r = .Ok o ∧ (∃ h : j < p'.tasks.val.length, p'.tasks.val[j].state = .Escalated) ∧
        ∃ a, a.val = min 255 (pool.tasks.val[j].retry.attempts.val + 1) ∧
          domain_effect.DomainEffect.NotifyLieutenant pool.tasks.val[j].key (some pr) (.PoisonPill a)
            (alloc.vec.Vec.new _) ∈ o.effects.val ⦄ := by
  unfold merge_queue.on_merge_queue_ejected
  step with find_active_task_index_by_pr_spec as ⟨o, ho⟩
  rw [hj] at ho
  cases o with
  | none => simp at ho
  | some idx =>
    simp only [Option.map_some, Option.some.injEq] at ho
    subst ho
    simp only
    step as ⟨t, ht⟩
    subst ht
    simp only [taskState_ne_eq, bind_ok]
    split
    · rename_i hc
      simp [hst] at hc
    simp only [transition_outcome.TransitionOutcome.empty, bind_ok]
    have h3 : (3 : Nat) ≤ Usize.max := by scalar_tac
    have h1 : (1 : Nat) ≤ Usize.max := by scalar_tac
    step with poison_pill_escalated pool idx pr reason rp now
      { events := alloc.vec.Vec.new _, effects := alloc.vec.Vec.new _ } hjl hlim (by simpa using h3)
      (by simpa using h1) as ⟨p1, o1, hb1, hesc, a, ha, hmem⟩
    exact ⟨o1, rfl, ⟨hb1, hesc⟩, a, ha, hmem⟩

/-! ### 容量仮定つきの全正当性（ハートビート側の失敗遷移）

`fault_worker_and_release` は上限判定の前に、担当スロットの deque を `global_queue` へ移す（`push_unique` の繰り返し）。
`global_queue` と deque の長さの和が `Usize.max` 未満なら失敗せず、上限到達なら定理 5 の結論が成り立つ。 -/

theorem drain_all_loop_spec (ld : local_deque.LocalDeque) (dr : alloc.vec.Vec task_key.TaskKey) (i : Usize)
    (hd : dr.val = ld.entries.val.take i.val) (hi : i.val ≤ ld.entries.val.length) :
    local_deque.LocalDeque.drain_all_loop ld dr i ⦃ v => v.val = ld.entries.val ⦄ := by
  unfold local_deque.LocalDeque.drain_all_loop
  by_cases hlt : i.val < ld.entries.val.length
  · have hc : i < alloc.vec.Vec.len ld.entries := by scalar_tac
    simp only [hc, ↓reduceIte]
    have hdl : dr.val.length < Usize.max := by
      rw [hd, List.length_take]; scalar_tac
    step as ⟨tk, htk⟩
    step as ⟨d1, hd1⟩
    step as ⟨i2, hi2⟩
    exact drain_all_loop_spec ld d1 i2
      (by rw [hd1, hd, htk, hi2, List.take_succ_eq_append_getElem hlt]) (by scalar_tac)
  · have hc : ¬ i < alloc.vec.Vec.len ld.entries := by scalar_tac
    simp only [hc, ↓reduceIte, WP.spec_ok]
    rw [hd, List.take_of_length_le (by omega)]
termination_by ld.entries.val.length - i.val
decreasing_by scalar_decr_tac

theorem drain_all_spec (ld : local_deque.LocalDeque) :
    local_deque.LocalDeque.drain_all ld ⦃ x => x.1.val = ld.entries.val ⦄ := by
  unfold local_deque.LocalDeque.drain_all
  step with drain_all_loop_spec ld (alloc.vec.Vec.new _) 0#usize (by simp) (by simp) as ⟨v, hv⟩
  simpa using hv

theorem push_unique_loop_spec (g : global_priority_queue.GlobalPriorityQueue) (k : task_key.TaskKey) (i : Usize)
    (hlen : g.entries.val.length < Usize.max) :
    global_priority_queue.GlobalPriorityQueue.push_unique_loop g k i ⦃ v =>
      v.val.length ≤ g.entries.val.length + 1 ⦄ := by
  unfold global_priority_queue.GlobalPriorityQueue.push_unique_loop
  by_cases hlt : i.val < g.entries.val.length
  · have hc : i < alloc.vec.Vec.len g.entries := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨tk, htk⟩
    step as ⟨b, hb⟩
    split
    · simp only [WP.spec_ok]; omega
    · step as ⟨i2, hi2⟩
      exact push_unique_loop_spec g k i2 hlen
  · have hc : ¬ i < alloc.vec.Vec.len g.entries := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨v, hv⟩
    simp [hv]
termination_by g.entries.val.length - i.val
decreasing_by scalar_tac

theorem push_unique_spec (g : global_priority_queue.GlobalPriorityQueue) (k : task_key.TaskKey)
    (hlen : g.entries.val.length < Usize.max) :
    global_priority_queue.GlobalPriorityQueue.push_unique g k ⦃ g' =>
      g'.entries.val.length ≤ g.entries.val.length + 1 ⦄ := by
  unfold global_priority_queue.GlobalPriorityQueue.push_unique
  step with push_unique_loop_spec g k 0#usize hlen as ⟨v, hv⟩
  simpa using hv

theorem spill_loop_spec (g : global_priority_queue.GlobalPriorityQueue) (dr : alloc.vec.Vec task_key.TaskKey)
    (i : Usize) (hcap : g.entries.val.length + (dr.val.length - i.val) < Usize.max) :
    pool_queries.spill_local_deque_to_global_loop g dr i ⦃ g' =>
      g'.entries.val.length ≤ g.entries.val.length + (dr.val.length - i.val) ⦄ := by
  unfold pool_queries.spill_local_deque_to_global_loop
  by_cases hlt : i.val < dr.val.length
  · have hc : i < alloc.vec.Vec.len dr := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨tk, htk⟩
    step with push_unique_spec g tk (by omega) as ⟨g1, hg1⟩
    step as ⟨i2, hi2⟩
    step with spill_loop_spec g1 dr i2 (by scalar_tac) as ⟨g2, hg2⟩
    scalar_tac
  · have hc : ¬ i < alloc.vec.Vec.len dr := by scalar_tac
    simp only [hc, ↓reduceIte, WP.spec_ok]
    omega
termination_by dr.val.length - i.val
decreasing_by scalar_tac

theorem spill_spec (p : repo_pool.RepoPool) (j : Usize) (hj : j.val < p.slots.val.length)
    (hcap : p.global_queue.entries.val.length + p.slots.val[j.val].local_deque.entries.val.length < Usize.max) :
    pool_queries.spill_local_deque_to_global p j ⦃ p' => p'.tasks = p.tasks ⦄ := by
  unfold pool_queries.spill_local_deque_to_global
  step as ⟨ws, back, hws, hback⟩
  step with drain_all_spec as ⟨dr, ld, hdr⟩
  have hdr' : dr.val.length = p.slots.val[j.val].local_deque.entries.val.length := by
    rw [hdr, hws]
  step with spill_loop_spec p.global_queue dr 0#usize (by simp only [hdr']; simpa using hcap) as ⟨g, hg⟩

set_option maxHeartbeats 2000000 in
theorem fault_worker_and_release_nofail (p : repo_pool.RepoPool) (si ti : Usize) (l : lease.Lease)
    (rp : retry_policy.RetryPolicy) (now : timestamp_secs.TimestampSecs) (hsi : si.val < p.slots.val.length)
    (hti : ti.val < p.tasks.val.length)
    (hcap : p.global_queue.entries.val.length + p.slots.val[si.val].local_deque.entries.val.length < Usize.max)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[ti.val].retry.attempts.val + 1)) :
    scheduling.fault_worker_and_release p si ti l rp now ⦃ _ _ => True ⦄ := by
  unfold scheduling.fault_worker_and_release
  step as ⟨ws, hws⟩
  step as ⟨t, ht⟩
  step as ⟨ws1, back, hws1, hback⟩
  subst hback hws1
  step as ⟨ws2, back1, hws2, hback1⟩
  subst hback1 hws2
  refine WP.spec_bind (spill_spec _ si ?hb ?hc) ?hk
  case hb => simpa [alloc.vec.Vec.set_val_eq] using hsi
  case hc => simpa [alloc.vec.Vec.set_val_eq] using hcap
  intro pool1 hp1
  have hp1' : pool1.tasks = p.tasks := hp1
  simp only [hp1']
  step as ⟨t1, back2, ht1, hback2⟩
  subst hback2 ht1
  simp only [transition_outcome.TransitionOutcome.empty, bind_ok]
  refine WP.spec_bind (push_event_spec _ _ ?l1) ?k1
  case l1 => first | (simp; done) | (simp; scalar_tac)
  intro o1 ⟨ho1, ho1'⟩
  refine WP.spec_bind (push_effect_spec _ _ ?l2) ?k2
  case l2 => rw [ho1']; first | (simp; done) | (simp; scalar_tac)
  intro o2 ⟨ho2, ho2'⟩
  step as ⟨t2, ht2⟩
  step as ⟨att, hatt⟩
  step as ⟨t3, back3, ht3, hback3⟩
  subst hback3
  step as ⟨rl, hrl⟩
  step as ⟨b, hb⟩
  have hbt : b = true := by
    rw [hb, hrl, decide_eq_true_eq]
    subst ht2
    simp only [alloc.vec.Vec.set_val_eq, List.getElem_set_self] at hatt
    omega
  simp only [hbt, ↓reduceIte]
  step as ⟨t4, back4, ht4, hback4⟩
  subst hback4
  step as ⟨t5, back5, ht5, hback5⟩
  subst hback5
  refine WP.spec_bind (push_event_spec _ _ ?l3) ?k3
  case l3 => rw [ho2', ho1]; first | (simp; done) | (simp; scalar_tac)
  intro o3 ⟨ho3, ho3'⟩
  refine WP.spec_bind (push_event_spec _ _ ?l4) ?k4
  case l4 => rw [ho3, ho2', ho1]; first | (simp; done) | (simp; scalar_tac)
  intro o4 ⟨ho4, ho4'⟩
  step as ⟨t6, ht6⟩
  refine WP.spec_bind (push_effect_spec _ _ ?l5) ?k5
  case l5 => rw [ho4', ho3', ho2, ho1']; first | (simp; done) | (simp; scalar_tac)
  intro o5 ⟨ho5, ho5'⟩
  simp

/-- 定理 5（ハートビート側の失敗遷移、容量仮定つきの全正当性）：`global_queue` と担当スロットの deque の長さの和が
`Usize.max` 未満で、失敗加算後の試行回数が上限に達するなら、失効は必ず成功し、タスクは `Escalated` となり、
`NotifyLieutenant` が生成される。 -/
theorem poison_pill_escalated_fault (p : repo_pool.RepoPool) (si ti : Usize) (l : lease.Lease)
    (rp : retry_policy.RetryPolicy) (now : timestamp_secs.TimestampSecs) (hsi : si.val < p.slots.val.length)
    (hti : ti.val < p.tasks.val.length)
    (hcap : p.global_queue.entries.val.length + p.slots.val[si.val].local_deque.entries.val.length < Usize.max)
    (hlim : rp.limit.val ≤ min 255 (p.tasks.val[ti.val].retry.attempts.val + 1)) :
    scheduling.fault_worker_and_release p si ti l rp now ⦃ o p' => PoisonConcl p p' ti.val hti o ⦄ :=
  spec_of_nofail_ok (fault_worker_and_release_nofail p si ti l rp now hsi hti hcap hlim)
    (fun ⟨_, _⟩ hx => poison_pill_escalated_fault_ok hti hlim hx)

end WorkstealDomainProofs

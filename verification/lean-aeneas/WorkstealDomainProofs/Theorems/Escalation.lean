import WorkstealDomainProofs.Theorems.PoisonPill
import WorkstealDomainProofs.Theorems.StaleEpoch
import WorkstealDomainProofs.Theorems.Observation
import WorkstealDomainProofs.Theorems.PoisonPillObservation

/-! 外部要因による `Escalated`（`escalate_task`、`REQ-WS-025`・`REQ-WS-026`）と手動完了（`complete_escalated_task`）、
および `Escalated` のタスクを GitHub 観測で動かさないこと（Quint の `noRestrictedAutoActionInv`）。

- 拒否（全正当性）：タスクがない・状態が対象外なら、必ず `Err` を返してプールを変えない。
- 受理（全正当性）：禁止操作の要求は、対象タスクを `Escalated`・リースなしにし、`NotifyLieutenant` を必ず生成する。
- 観測の無視（全正当性）：`Escalated` のタスクへの Merge Queue 投入・マージ・脱落の観測は、必ず
  `Ok(ObservationIgnored)` を返してプールを変えない。`Open` 観測は主状態を変えずにメタデータだけを同期するので対象外。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem findKey_none_of {l : List task.Task} {k : task_key.TaskKey} (h : ∀ t ∈ l, t.key ≠ k) :
    findKey l k = none := by
  unfold findKey
  rw [List.findIdx?_eq_none_iff]
  intro t ht
  simpa using h t ht

theorem findKey_isSome_of {l : List task.Task} {k : task_key.TaskKey} (h : ∃ t ∈ l, t.key = k) :
    findKey l k ≠ none := by
  intro hn
  unfold findKey at hn
  rw [List.findIdx?_eq_none_iff] at hn
  obtain ⟨t, ht, htk⟩ := h
  exact absurd htk (by simpa using hn t ht)

/-! ### 拒否（全正当性） -/

/-- `escalate_task`：キー `k` のタスクがなければ、必ず `Err TaskNotFound` を返してプールを変えない。 -/
theorem escalate_task_rejects_not_found (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (c : external_escalation_cause.ExternalEscalationCause) (hnone : ∀ t ∈ p.tasks.val, t.key ≠ k) :
    task_ops.escalate_task p k c ⦃ r p' => r = .Err .TaskNotFound ∧ p' = p ⦄ := by
  unfold task_ops.escalate_task
  step with find_task_index_spec as ⟨o, ho⟩
  rw [findKey_none_of hnone] at ho
  cases o with
  | none => simp
  | some _ => simp at ho

/-- `escalate_task`：キー `k` のタスクが `Completed` または `Escalated` なら、必ず `Err InvalidStateTransition` を
返してプールを変えない（状態を変える前に判定する）。 -/
theorem escalate_task_rejects_terminal (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (c : external_escalation_cause.ExternalEscalationCause) (hex : ∃ t ∈ p.tasks.val, t.key = k)
    (hterm : ∀ t ∈ p.tasks.val, t.key = k → t.state = .Completed ∨ t.state = .Escalated) :
    task_ops.escalate_task p k c ⦃ r p' => r = .Err .InvalidStateTransition ∧ p' = p ⦄ := by
  unfold task_ops.escalate_task
  step with find_task_index_spec as ⟨o, ho⟩
  cases o with
  | none => exact absurd (by simpa using ho.symm) (findKey_isSome_of hex)
  | some idx =>
    obtain ⟨hj, hkey⟩ := findKey_some (by simpa using ho.symm)
    simp only
    step as ⟨t, ht⟩
    rcases hterm t (by rw [ht]; exact List.getElem_mem hj) (by rw [ht]; exact hkey) with hs | hs <;> simp [hs]

/-- `complete_escalated_task`：キー `k` のタスクがなければ、必ず `Err TaskNotFound` を返してプールを変えない。 -/
theorem complete_escalated_task_rejects_not_found (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (hnone : ∀ t ∈ p.tasks.val, t.key ≠ k) :
    task_ops.complete_escalated_task p k ⦃ r p' => r = .Err .TaskNotFound ∧ p' = p ⦄ := by
  unfold task_ops.complete_escalated_task
  step with find_task_index_spec as ⟨o, ho⟩
  rw [findKey_none_of hnone] at ho
  cases o with
  | none => simp
  | some _ => simp at ho

/-- `complete_escalated_task`：キー `k` のタスクが `Escalated` でなければ、必ず `Err InvalidStateTransition` を返して
プールを変えない。 -/
theorem complete_escalated_task_rejects_non_escalated (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (hex : ∃ t ∈ p.tasks.val, t.key = k) (hne : ∀ t ∈ p.tasks.val, t.key = k → t.state ≠ .Escalated) :
    task_ops.complete_escalated_task p k ⦃ r p' => r = .Err .InvalidStateTransition ∧ p' = p ⦄ := by
  unfold task_ops.complete_escalated_task
  step with find_task_index_spec as ⟨o, ho⟩
  cases o with
  | none => exact absurd (by simpa using ho.symm) (findKey_isSome_of hex)
  | some idx =>
    obtain ⟨hj, hkey⟩ := findKey_some (by simpa using ho.symm)
    simp only
    step as ⟨t, ht⟩
    have hs := hne t (by rw [ht]; exact List.getElem_mem hj) (by rw [ht]; exact hkey)
    simp [taskState_ne_eq, hs]

/-! ### 受理（全正当性） -/

theorem taskKey_ne_eq (a b : task_key.TaskKey) :
    core.cmp.PartialEq.ne.trait_default task_key.TaskKey.Insts.CoreCmpPartialEqTaskKey a b = ok (decide (a ≠ b)) := by
  simp [core.cmp.PartialEq.ne.trait_default, core.cmp.PartialEq.ne.default, taskKey_eq_spec]

theorem remove_key_loop_nofail (g : global_priority_queue.GlobalPriorityQueue) (k : task_key.TaskKey)
    (next : alloc.vec.Vec task_key.TaskKey) (i : Usize) (hn : next.val.length ≤ i.val) :
    global_priority_queue.GlobalPriorityQueue.remove_key_loop g k next i ⦃ _ => True ⦄ := by
  unfold global_priority_queue.GlobalPriorityQueue.remove_key_loop
  by_cases hlt : i.val < g.entries.val.length
  · have hc : i < alloc.vec.Vec.len g.entries := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨cur, hcur⟩
    simp only [taskKey_ne_eq, bind_ok]
    split
    · step as ⟨n1, hn1⟩
      step as ⟨i2, hi2⟩
      exact remove_key_loop_nofail g k n1 i2 (by simp [hn1]; scalar_tac)
    · step as ⟨i2, hi2⟩
      exact remove_key_loop_nofail g k next i2 (by scalar_tac)
  · have hc : ¬ i < alloc.vec.Vec.len g.entries := by scalar_tac
    simp [hc]
termination_by g.entries.val.length - i.val
decreasing_by all_goals scalar_decr_tac

theorem remove_key_nofail (g : global_priority_queue.GlobalPriorityQueue) (k : task_key.TaskKey) :
    global_priority_queue.GlobalPriorityQueue.remove_key g k ⦃ _ => True ⦄ := by
  unfold global_priority_queue.GlobalPriorityQueue.remove_key
  step with remove_key_loop_nofail g k (alloc.vec.Vec.new _) 0#usize (by simp)

theorem find_slot_index_loop_nofail (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (i : Usize) :
    pool_queries.find_slot_index_loop p w i ⦃ o => ∀ j, o = some j → j.val < p.slots.val.length ⦄ := by
  unfold pool_queries.find_slot_index_loop
  by_cases hlt : i.val < p.slots.val.length
  · have hc : i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨ws, hws⟩
    simp only [workerKey_eq_eq, bind_ok]
    split
    · simp [hlt]
    · step as ⟨i2, hi2⟩
      exact find_slot_index_loop_nofail p w i2
  · have hc : ¬ i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp [hc]
termination_by p.slots.val.length - i.val
decreasing_by scalar_decr_tac

theorem release_worker_slot_tasks (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) :
    pool_queries.release_worker_slot p w ⦃ p' => p'.tasks = p.tasks ⦄ := by
  unfold pool_queries.release_worker_slot pool_queries.find_slot_index
  step with find_slot_index_loop_nofail p w 0#usize as ⟨o, ho⟩
  cases o with
  | none => simp
  | some j =>
    have hj := ho j rfl
    simp only
    step as ⟨ws, back, hws, hback⟩
    subst hback
    step as ⟨ws1, back1, hws1, hback1⟩

/-- 外部要因から通知の原因への写像（`ExternalEscalationCause::escalation_reason` の参照仕様）。 -/
def externalReason : external_escalation_cause.ExternalEscalationCause → escalation_reason.EscalationReason
  | .RestrictedAction a => .RestrictedAction a
  | .UnpushedDiffUnsafe => .UnpushedDiffUnsafe

theorem escalation_reason_spec (c : external_escalation_cause.ExternalEscalationCause) :
    external_escalation_cause.ExternalEscalationCause.escalation_reason c ⦃ r => r = externalReason c ⦄ := by
  unfold external_escalation_cause.ExternalEscalationCause.escalation_reason
  cases c <;> simp [externalReason]

/-- `release_worker_slot` の成功時の性質：ワーカー `w` のスロットがあれば、`w` のスロットが `Idle`・担当なしになる。 -/
theorem release_worker_slot_ok {p p' : repo_pool.RepoPool} {w : worker_key.WorkerKey}
    (hx : pool_queries.release_worker_slot p w = ok p') (hex : ∃ s ∈ p.slots.val, s.worker_key = w) :
    ∃ s ∈ p'.slots.val, s.worker_key = w ∧ s.state = .Idle ∧ s.current_task = none := by
  unfold pool_queries.release_worker_slot at hx
  pstep hx as o2 ho2
  obtain ⟨hs1, hs2⟩ := find_slot_index_ok _ _ ho2
  cases o2 with
  | none =>
    obtain ⟨s, hs, hsw⟩ := hex
    exact absurd hsw (hs2 rfl s hs)
  | some j =>
    obtain ⟨hj, hsj⟩ := hs1 j rfl
    simp only at hx
    pmut hx; pmut hx
    simp only [ok_eq_ok_iff] at hx
    have hjl : j.val < p'.slots.val.length := by rw [← hx]; simp [alloc.vec.Vec.set_val_eq, hj]
    refine ⟨p'.slots.val[j.val], List.getElem_mem hjl, ?_, ?_, ?_⟩ <;> subst hx <;>
      simp [alloc.vec.Vec.set_val_eq, hsj]

/-- 受理の結論：キー `k` のタスクが `Escalated`・リースなし・`next_retry_at = none` になり、`attempts` は変わらず、
有効リースがあった場合は担当スロットが `Idle`・担当なしになり、原因 `reason` の `NotifyLieutenant` がある。 -/
def EscalatedConcl (p : repo_pool.RepoPool) (k : task_key.TaskKey) (reason : escalation_reason.EscalationReason)
    (r : core.result.Result transition_outcome.TransitionOutcome domain_error.DomainError)
    (p' : repo_pool.RepoPool) : Prop :=
  ∃ o, r = .Ok o ∧
    (∃ i, ∃ hi : i < p'.tasks.val.length, p'.tasks.val[i].key = k ∧ p'.tasks.val[i].state = .Escalated ∧
      p'.tasks.val[i].active_lease = none ∧ p'.tasks.val[i].retry.next_retry_at = none ∧
      ∃ hi0 : i < p.tasks.val.length, p'.tasks.val[i].retry.attempts = p.tasks.val[i].retry.attempts ∧
        ∀ l, p.tasks.val[i].active_lease = some l → (∃ s ∈ p.slots.val, s.worker_key = l.worker_key) →
          ∃ s ∈ p'.slots.val, s.worker_key = l.worker_key ∧ s.state = .Idle ∧ s.current_task = none) ∧
    ∃ pr, domain_effect.DomainEffect.NotifyLieutenant k pr reason (alloc.vec.Vec.new _) ∈ o.effects.val

set_option maxHeartbeats 2000000 in
/-- `escalate_task` は失敗しない（タスクの検索・状態の判定・リースの解放・キューの再構築・結果への追記のいずれも
`ok` で返る）。 -/
theorem escalate_task_nofail (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (c : external_escalation_cause.ExternalEscalationCause) :
    task_ops.escalate_task p k c ⦃ _ _ => True ⦄ := by
  unfold task_ops.escalate_task
  step with find_task_index_spec as ⟨o, ho⟩
  cases o with
  | none => simp
  | some idx =>
    obtain ⟨hj, -⟩ := findKey_some (by simpa using ho.symm)
    simp only
    step as ⟨t, ht⟩
    cases hst : t.state <;> simp only [bind_ok, Aeneas.Std.uncurry_apply_pair, Bool.false_eq_true, ↓reduceIte] <;>
      (try simp)
    all_goals
      step with escalation_reason_spec as ⟨reason, hreason⟩
      simp only [transition_outcome.TransitionOutcome.empty, bind_ok]
      split
      · simp only [bind_ok]
        step with remove_key_nofail as ⟨gq⟩
        step as ⟨t1, back, ht1, hback⟩
        subst hback
        step as ⟨t2, back1, ht2, hback1⟩
        subst hback1
        refine WP.spec_bind (push_event_spec _ _ ?l1) (fun o2 ho2 => ?_)
        case l1 => first | (simp; done) | (simp; scalar_tac)
        obtain ⟨ho2, ho2'⟩ := ho2
        refine WP.spec_bind (push_event_spec _ _ ?l2) (fun o3 ho3 => ?_)
        case l2 => rw [ho2]; first | (simp; done) | (simp; scalar_tac)
        obtain ⟨ho3, ho3'⟩ := ho3
        step as ⟨t3, ht3⟩
        refine WP.spec_bind (push_effect_spec _ _ ?l3) (fun o4 _ => ?_)
        case l3 => rw [ho3', ho2']; first | (simp; done) | (simp; scalar_tac)
        simp
      · simp only [Aeneas.Std.bind_assoc]
        step as ⟨x, hx1, hx2⟩
        obtain ⟨t1, back⟩ := x
        subst hx1 hx2
        simp only [Aeneas.Std.uncurry_apply_pair, Aeneas.Std.bind_assoc]
        refine WP.spec_bind (release_worker_slot_tasks _ _) (fun pool2 hp2 => ?_)
        refine WP.spec_bind (push_effect_spec _ _ ?l0) (fun out2 hout2 => ?_)
        case l0 => first | (simp; done) | (simp; scalar_tac)
        obtain ⟨hout2, hout2'⟩ := hout2
        simp only [bind_ok]
        have hl2 : idx.val < pool2.tasks.val.length := by
          simp_all [alloc.vec.Vec.set_val_eq]
        step with remove_key_nofail as ⟨gq⟩
        step as ⟨t4, back4, ht4, hback4⟩
        subst hback4
        step as ⟨t5, back5, ht5, hback5⟩
        subst hback5
        refine WP.spec_bind (push_event_spec _ _ ?l1) (fun o2 ho2 => ?_)
        case l1 => rw [hout2']; first | (simp; done) | (simp; scalar_tac)
        obtain ⟨ho2, ho2'⟩ := ho2
        refine WP.spec_bind (push_event_spec _ _ ?l2) (fun o3 ho3 => ?_)
        case l2 => rw [ho2, hout2']; first | (simp; done) | (simp; scalar_tac)
        obtain ⟨ho3, ho3'⟩ := ho3
        step as ⟨t3, ht3⟩
        refine WP.spec_bind (push_effect_spec _ _ ?l3) (fun o4 _ => ?_)
        case l3 => rw [ho3', ho2', hout2]; first | (simp; done) | (simp; scalar_tac)
        simp

/-- 受理の成功時の性質（部分正当性）：キー `k` のタスクが `Escalated`・リースなしになり、原因の `NotifyLieutenant` が
ある。 -/
theorem escalate_task_ok {p p' : repo_pool.RepoPool} {k : task_key.TaskKey}
    {c : external_escalation_cause.ExternalEscalationCause} {r} (hex : ∃ t ∈ p.tasks.val, t.key = k)
    (hnt : ∀ t ∈ p.tasks.val, t.key = k → t.state ≠ .Completed ∧ t.state ≠ .Escalated)
    (hx : task_ops.escalate_task p k c = ok (r, p')) :
    EscalatedConcl p k (externalReason c) r p' := by
  unfold task_ops.escalate_task at hx
  pstep hx as o ho
  have ho' := spec_of_eq_ok (find_task_index_spec p k) ho
  cases o with
  | none => exact absurd (by simpa using ho'.symm) (findKey_isSome_of hex)
  | some idx =>
    obtain ⟨hj, hkey⟩ := findKey_some (by simpa using ho'.symm)
    simp only at hx
    pidx hx as hi
    pstep hx as ⟨prev, b⟩ hpb
    have hbf : b = false := by
      obtain ⟨hnc, hne⟩ := hnt _ (List.getElem_mem hi) hkey
      cases hs : p.tasks.val[idx.val].state <;> simp_all
    subst hbf
    clear hpb
    simp only [Bool.false_eq_true, ↓reduceIte] at hx
    pstep hx as reason hreason
    have hreason' := spec_of_eq_ok (escalation_reason_spec c) hreason
    pstep hx as out hout
    unfold transition_outcome.TransitionOutcome.empty at hout
    simp only [ok_eq_ok_iff] at hout
    subst hout
    pstep hx as ⟨pool1, out1⟩ hp1
    have hP : ∃ hl1 : idx.val < pool1.tasks.val.length, pool1.tasks.val[idx.val].key = k ∧
        pool1.tasks.val[idx.val].active_lease = none ∧ pool1.tasks.val[idx.val].retry = p.tasks.val[idx.val].retry ∧
        ∀ l, p.tasks.val[idx.val].active_lease = some l → (∃ s ∈ p.slots.val, s.worker_key = l.worker_key) →
          ∃ s ∈ pool1.slots.val, s.worker_key = l.worker_key ∧ s.state = .Idle ∧ s.current_task = none := by
      split at hp1
      · rename_i hnl
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
        obtain ⟨rfl, rfl⟩ := hp1
        refine ⟨hi, hkey, hnl, rfl, fun l hl => ?_⟩
        rw [hnl] at hl
        cases hl
      · rename_i l0 hl0
        pmut hp1
        pstep hp1 as p2 hp2
        have ht2 := spec_of_eq_ok (release_worker_slot_tasks _ _) hp2
        have hs2 := release_worker_slot_ok hp2
        pstep hp1 as out2 hout2
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
        obtain ⟨rfl, rfl⟩ := hp1
        refine ⟨by simp [ht2, alloc.vec.Vec.set_val_eq, hi], by simp [ht2, alloc.vec.Vec.set_val_eq, hkey],
          by simp [ht2, alloc.vec.Vec.set_val_eq], by simp [ht2, alloc.vec.Vec.set_val_eq], fun l hl hexs => ?_⟩
        rw [hl0, Option.some.injEq] at hl
        subst hl
        exact hs2 hexs
    obtain ⟨hl1, hk1, hn1, hr1, hs1⟩ := hP
    pstep hx as gq hgq
    pmut hx; pmut hx
    pstep hx as o2 ho2
    pstep hx as o3 ho3
    pidx hx as hi3
    pstep hx as o4 ho4
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl⟩ := hx
    have hmem : ∃ pr, domain_effect.DomainEffect.NotifyLieutenant k pr reason (alloc.vec.Vec.new _) ∈ o4.effects.val :=
      ⟨_, by rw [(push_effect_ok ho4).1]; exact List.mem_append_right _ (List.mem_singleton_self _)⟩
    rw [hreason'] at hmem
    refine ⟨o4, rfl, ⟨idx.val, by simp [alloc.vec.Vec.set_val_eq, hl1], ?_, ?_, ?_, ?_, hi, ?_, hs1⟩, hmem⟩
    · simp [alloc.vec.Vec.set_val_eq, hk1]
    · simp [alloc.vec.Vec.set_val_eq]
    · simp [alloc.vec.Vec.set_val_eq, hn1]
    · simp [alloc.vec.Vec.set_val_eq]
    · simp [alloc.vec.Vec.set_val_eq, hr1]

/-- 受理（全正当性）：`Completed`・`Escalated` 以外のタスクへの `escalate_task` は必ず成功し、タスクを `Escalated`・
リースなしにして、原因の `NotifyLieutenant` を生成する。 -/
theorem escalate_task_accepts (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (c : external_escalation_cause.ExternalEscalationCause) (hex : ∃ t ∈ p.tasks.val, t.key = k)
    (hnt : ∀ t ∈ p.tasks.val, t.key = k → t.state ≠ .Completed ∧ t.state ≠ .Escalated) :
    task_ops.escalate_task p k c ⦃ r p' => EscalatedConcl p k (externalReason c) r p' ⦄ :=
  spec_of_nofail_ok (escalate_task_nofail p k c) (fun ⟨_, _⟩ hx => escalate_task_ok hex hnt hx)

/-- 受理（全正当性、`REQ-WS-025`）：禁止操作の要求を受けた `Completed`・`Escalated` 以外のタスクは、必ず
`Escalated`・リースなしになり、原因 `RestrictedAction a` の `NotifyLieutenant` が生成される。 -/
theorem restricted_action_escalated (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (a : restricted_action.RestrictedAction) (hex : ∃ t ∈ p.tasks.val, t.key = k)
    (hnt : ∀ t ∈ p.tasks.val, t.key = k → t.state ≠ .Completed ∧ t.state ≠ .Escalated) :
    task_ops.escalate_task p k (.RestrictedAction a) ⦃ r p' => EscalatedConcl p k (.RestrictedAction a) r p' ⦄ :=
  escalate_task_accepts p k (.RestrictedAction a) hex hnt

/-! ### `Escalated` は観測で動かない（部分正当性：主状態とリースなしを保つ） -/

theorem transition_task_to_merge_queue_escalated_ok {p q : repo_pool.RepoPool} {i : Usize} {obs out b o}
    (hi : i.val < p.tasks.val.length) (hst : p.tasks.val[i.val].state = .Escalated)
    (hx : merge_queue.transition_task_to_merge_queue p i obs out = ok (b, q, o)) : q = p := by
  unfold merge_queue.transition_task_to_merge_queue at hx
  pidx hx as hi0
  pstep hx as ⟨prev, bb⟩ hpb
  rw [hst] at hpb
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hpb
  obtain ⟨-, rfl⟩ := hpb
  split at hx
  · pfinish hx
    exact hx.2.1.symm
  · rename_i hne
    exact absurd rfl hne

theorem transition_task_to_merged_escalated_ok {p q : repo_pool.RepoPool} {i : Usize} {closed now out o}
    (hi : i.val < p.tasks.val.length) (hst : p.tasks.val[i.val].state = .Escalated)
    (hx : merge_queue.transition_task_to_merged p i closed now out = ok (q, o)) : q = p := by
  unfold merge_queue.transition_task_to_merged at hx
  pidx hx as hi0
  pstep hx as ⟨prev, bb⟩ hpb
  rw [hst] at hpb
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hpb
  obtain ⟨-, rfl⟩ := hpb
  split at hx
  · pfinish hx
    exact hx.1.symm
  · rename_i hne
    exact absurd rfl hne

/-- 主状態の適用（`apply_observed_state`）は、`Escalated` のタスクについてはプールを変えない。 -/
theorem apply_observed_state_escalated {p p3 : repo_pool.RepoPool} {i : Usize}
    {obs : github_observation.GitHubObservation} {rp g now out r out3}
    (hi : i.val < p.tasks.val.length) (hst : p.tasks.val[i.val].state = .Escalated)
    (hx : merge_queue.apply_observed_state p i obs rp g now out = ok (r, p3, out3)) : p3 = p := by
  unfold merge_queue.apply_observed_state at hx
  pidx hx as hi0
  split at hx
  · pstep hx as b hb
    split at hx
    · rename_i hbt
      rw [taskState_eq_eq, ok_eq_ok_iff] at hb
      subst hb
      simp [hst] at hbt
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      exact hx.2.1.symm
  · pstep hx as ⟨b0, q1, o1⟩ hq1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, -⟩ := hx
    exact transition_task_to_merge_queue_escalated_ok hi hst hq1
  · pstep hx as b hb
    split at hx
    · rename_i hbt
      rw [taskState_eq_eq, ok_eq_ok_iff] at hb
      subst hb
      simp [hst] at hbt
    · pstep hx as ⟨q1, o1⟩ hq1
      have hq := transition_task_to_merged_escalated_ok hi hst hq1
      subst hq
      pidx hx as hi1
      pstep hx as b1 hb1
      split at hx
      · rename_i hbt
        rw [taskState_eq_eq, ok_eq_ok_iff] at hb1
        subst hb1
        simp [hst] at hbt
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        exact hx.2.1.symm
  · pstep hx as b hb
    split at hx
    · rename_i hbt
      rw [taskState_eq_eq, ok_eq_ok_iff] at hb
      subst hb
      simp [hst] at hbt
    · pfinish hx
      exact hx.2.1.symm

/-- 観測の後半（メタデータ・依存の同期と主状態の適用）は、`Escalated` のタスクの主状態を保つ。 -/
theorem escalated_obs_tail {p p' : repo_pool.RepoPool} {i : Usize} {obs : github_observation.GitHubObservation}
    {nl : alloc.vec.Vec issue_number.IssueNumber} {rp g now r}
    (hi : i.val < p.tasks.val.length) (hst : p.tasks.val[i.val].state = .Escalated)
    (hx : obsTail p i obs nl rp g now = ok (r, p')) :
    ∃ h : i.val < p'.tasks.val.length, p'.tasks.val[i.val].state = .Escalated := by
  unfold obsTail at hx
  pstep hx as out0 hout0
  pstep hx as ⟨p1, o1⟩ h1
  obtain ⟨hi1, y1, hp1, ⟨hs1, -, -⟩, -⟩ := update_existing_task_metadata_keeps h1
  have hl1 : i.val < p1.tasks.val.length := by rw [hp1]; simpa [alloc.vec.Vec.set_val_eq] using hi1
  have hst1 : p1.tasks.val[i.val].state = .Escalated := by simp [hp1, alloc.vec.Vec.set_val_eq, hs1, hst]
  pstep hx as ⟨p2, o2⟩ h2
  obtain ⟨⟨y2, hp2, ⟨hs2, -, -⟩, -⟩, -⟩ := sync_task_blocked_state_keeps h2 hl1 (Or.inr hst1)
  have hl2 : i.val < p2.tasks.val.length := by rw [hp2]; simpa [alloc.vec.Vec.set_val_eq] using hl1
  have hst2 : p2.tasks.val[i.val].state = .Escalated := by simp [hp2, alloc.vec.Vec.set_val_eq, hs2, hst1]
  pstep hx as ⟨r3, p3, o3⟩ h3
  have hp3 := apply_observed_state_escalated hl2 hst2 h3
  subst hp3
  pstep hx as cf hcf
  cases cf with
  | Continue v =>
    simp only at hx
    pstep hx as ⟨p4, o4⟩ h4
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    rw [← hx.2]
    obtain ⟨⟨y4, hp4, ⟨hs4, -, -⟩, -⟩, -⟩ := sync_task_blocked_state_keeps h4 hl2 (Or.inr hst2)
    exact ⟨by rw [hp4]; simpa [alloc.vec.Vec.set_val_eq] using hl2, by simp [hp4, alloc.vec.Vec.set_val_eq, hs4, hst2]⟩
  | Break v =>
    simp only at hx
    pfinish hx
    rw [← hx.2]
    exact ⟨hl2, hst2⟩

set_option maxHeartbeats 1000000 in
/-- 既存タスクへの観測は、`Escalated` のタスクの主状態を保つ（無視・拒否・メタデータ同期のいずれの経路でも）。 -/
theorem escalated_obs_existing {p p' : repo_pool.RepoPool} {i : Usize} {obs : github_observation.GitHubObservation}
    {rp g now r} (hi : i.val < p.tasks.val.length) (hst : p.tasks.val[i.val].state = .Escalated)
    (hx : merge_queue.apply_observation_to_existing p i obs rp g now = ok (r, p')) :
    ∃ h : i.val < p'.tasks.val.length, p'.tasks.val[i.val].state = .Escalated := by
  unfold merge_queue.apply_observation_to_existing at hx
  pidx hx as hi0
  pstep hx as b hb
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact ⟨hi, hst⟩
  pstep hx as b1 hb1
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact ⟨hi, hst⟩
  pstep hx as b2 hb2
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact ⟨hi, hst⟩
  pstep hx as b3 hb3
  pstep hx as nl hnl
  pstep hx as b4 hb4
  split at hx
  · split at hx
    · exact escalated_obs_tail hi hst hx
    · pstep hx as b5 hb5
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨hi, hst⟩
      · exact escalated_obs_tail hi hst hx
  · pstep hx as b5 hb5
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨hi, hst⟩
    · split at hx
      · exact escalated_obs_tail hi hst hx
      · pstep hx as b6 hb6
        split at hx
        · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨hi, hst⟩
        · exact escalated_obs_tail hi hst hx

/-- `Escalated` は観測で動かない（`noRestrictedAutoActionInv` の Lean 側の裏付け）：既存の `Escalated` のタスクへの
`apply_github_observation` は、観測の種別（`Open`・`InMergeQueue`・`Merged`・`Ejected`）によらず、`ok` で返ったならば
そのタスクを `Escalated`・リースなしのまま保つ。メタデータと依存（`blocked_by_issues`）の同期は適用される。 -/
theorem escalated_preserved_by_observation {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) {k ek : task_key.TaskKey} {obs : github_observation.GitHubObservation} {rp g now r}
    {j : Nat} (hkey : obs.task_key = some ek) (hj : findKey p.tasks.val ek = some j)
    (hesc : ∀ hjl : j < p.tasks.val.length, p.tasks.val[j].state = .Escalated)
    (hx : merge_queue.apply_github_observation p k obs rp g now = ok (r, p')) :
    ∃ hj' : j < p'.tasks.val.length, p'.tasks.val[j].state = .Escalated ∧ p'.tasks.val[j].active_lease = none := by
  have w := wf_apply_github_observation h hx
  obtain ⟨hjl, -⟩ := findKey_some hj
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
    obtain ⟨hj', hst'⟩ := escalated_obs_existing hjl (hesc hjl) hx
    refine ⟨hj', hst', ?_⟩
    cases hl : p'.tasks.val[idx.val].active_lease with
    | none => rfl
    | some l =>
      have hA := (w.assigned_iff_lease _ (List.getElem_mem hj')).mpr (by simp [hl])
      rw [hst'] at hA
      cases hA

/-! ### `complete_escalated_task` の受理（全正当性） -/

theorem local_remove_key_loop_nofail (d : local_deque.LocalDeque) (k : task_key.TaskKey)
    (next : alloc.vec.Vec task_key.TaskKey) (i : Usize) (hn : next.val.length ≤ i.val) :
    local_deque.LocalDeque.remove_key_loop d k next i ⦃ _ => True ⦄ := by
  unfold local_deque.LocalDeque.remove_key_loop
  by_cases hlt : i.val < d.entries.val.length
  · have hc : i < alloc.vec.Vec.len d.entries := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨cur, hcur⟩
    simp only [taskKey_ne_eq, bind_ok]
    split
    · step as ⟨n1, hn1⟩
      step as ⟨i2, hi2⟩
      exact local_remove_key_loop_nofail d k n1 i2 (by simp [hn1]; scalar_tac)
    · step as ⟨i2, hi2⟩
      exact local_remove_key_loop_nofail d k next i2 (by scalar_tac)
  · have hc : ¬ i < alloc.vec.Vec.len d.entries := by scalar_tac
    simp [hc]
termination_by d.entries.val.length - i.val
decreasing_by all_goals scalar_decr_tac

theorem local_remove_key_nofail (d : local_deque.LocalDeque) (k : task_key.TaskKey) :
    local_deque.LocalDeque.remove_key d k ⦃ _ => True ⦄ := by
  unfold local_deque.LocalDeque.remove_key
  step with local_remove_key_loop_nofail d k (alloc.vec.Vec.new _) 0#usize (by simp)

theorem remove_from_all_local_deques_loop_nofail (n : Nat) (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (i : Usize) (hn : p.slots.val.length = n) :
    pool_queries.remove_from_all_local_deques_loop p k i ⦃ _ => True ⦄ := by
  unfold pool_queries.remove_from_all_local_deques_loop
  by_cases hlt : i.val < p.slots.val.length
  · have hc : i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨ws, back, hws, hback⟩
    subst hback
    step with local_remove_key_nofail as ⟨ld⟩
    step as ⟨i2, hi2⟩
    exact remove_from_all_local_deques_loop_nofail n _ k i2 (by simp [alloc.vec.Vec.set_val_eq, hn])
  · have hc : ¬ i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp [hc]
termination_by n - i.val
decreasing_by scalar_decr_tac

theorem remove_from_all_local_deques_nofail (p : repo_pool.RepoPool) (k : task_key.TaskKey) :
    pool_queries.remove_from_all_local_deques p k ⦃ _ => True ⦄ := by
  unfold pool_queries.remove_from_all_local_deques
  step with remove_from_all_local_deques_loop_nofail p.slots.val.length p k 0#usize rfl as ⟨x⟩

theorem retry_reset_spec (rt : retry_tracker.RetryTracker) :
    retry_tracker.RetryTracker.reset rt ⦃ r => r.attempts.val = 0 ∧ r.next_retry_at = none ⦄ := by
  unfold retry_tracker.RetryTracker.reset attempt_count.AttemptCount.zero
  simp

set_option maxHeartbeats 2000000 in
/-- `complete_escalated_task` は失敗しない。 -/
theorem complete_escalated_task_nofail (p : repo_pool.RepoPool) (k : task_key.TaskKey) :
    task_ops.complete_escalated_task p k ⦃ _ _ => True ⦄ := by
  unfold task_ops.complete_escalated_task
  step with find_task_index_spec as ⟨o, ho⟩
  cases o with
  | none => simp
  | some idx =>
    obtain ⟨hj, -⟩ := findKey_some (by simpa using ho.symm)
    simp only
    step as ⟨t, ht⟩
    simp only [taskState_ne_eq, bind_ok]
    split
    · simp
    · step as ⟨t1, back, ht1, hback⟩
      subst hback
      step as ⟨t2, back1, ht2, hback1⟩
      subst hback1
      step with retry_reset_spec as ⟨rt, hrt⟩
      step as ⟨t3, back2, ht3, hback2⟩
      subst hback2
      step with remove_key_nofail as ⟨gq⟩
      step with remove_from_all_local_deques_nofail as ⟨pool1⟩
      simp only [transition_outcome.TransitionOutcome.empty, bind_ok]
      refine WP.spec_bind (push_event_spec _ _ ?l1) (fun _ _ => ?_)
      case l1 => first | (simp; done) | (simp; scalar_tac)
      simp

/-- `complete_escalated_task` の成功時の性質（部分正当性）：キー `k` のタスクが `Completed`・`attempts = 0`・
`unclosed_issue_notified = false` になる。 -/
theorem complete_escalated_task_ok {p p' : repo_pool.RepoPool} {k : task_key.TaskKey} {r}
    (hex : ∃ t ∈ p.tasks.val, t.key = k) (hesc : ∀ t ∈ p.tasks.val, t.key = k → t.state = .Escalated)
    (hx : task_ops.complete_escalated_task p k = ok (r, p')) :
    ∃ o, r = .Ok o ∧ ∃ i, ∃ hi : i < p'.tasks.val.length, p'.tasks.val[i].key = k ∧
      p'.tasks.val[i].state = .Completed ∧ p'.tasks.val[i].retry.attempts.val = 0 ∧
      p'.tasks.val[i].unclosed_issue_notified = false := by
  unfold task_ops.complete_escalated_task at hx
  pstep hx as o ho
  have ho' := spec_of_eq_ok (find_task_index_spec p k) ho
  cases o with
  | none => exact absurd (by simpa using ho'.symm) (findKey_isSome_of hex)
  | some idx =>
    obtain ⟨hj, hkey⟩ := findKey_some (by simpa using ho'.symm)
    simp only at hx
    pidx hx as hi
    pstep hx as b hb
    have hst := hesc _ (List.getElem_mem hi) hkey
    rw [taskState_ne_eq, ok_eq_ok_iff] at hb
    subst hb
    simp only [hst, ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte] at hx
    pmut hx; pmut hx
    pstep hx as rt hrt
    have hrt' := spec_of_eq_ok (retry_reset_spec _) hrt
    pmut hx
    pstep hx as gq hgq
    pstep hx as pool1 hp1
    obtain ⟨hp1t, -, -⟩ := remove_from_all_local_deques_eq _ _ hp1
    pstep hx as out hout
    pstep hx as o1 ho1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl⟩ := hx
    refine ⟨o1, rfl, idx.val, by simp [hp1t, alloc.vec.Vec.set_val_eq, hi], ?_, ?_, ?_, ?_⟩
    · simp [hp1t, alloc.vec.Vec.set_val_eq, hkey]
    · simp [hp1t, alloc.vec.Vec.set_val_eq]
    · simp [hp1t, alloc.vec.Vec.set_val_eq, hrt'.1]
    · simp [hp1t, alloc.vec.Vec.set_val_eq]

/-- 受理（全正当性、Q3）：`Escalated` のタスクへの `complete_escalated_task` は必ず成功し、タスクを `Completed`・
`attempts = 0`・`unclosed_issue_notified = false` にする。 -/
theorem complete_escalated_task_accepts (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (hex : ∃ t ∈ p.tasks.val, t.key = k) (hesc : ∀ t ∈ p.tasks.val, t.key = k → t.state = .Escalated) :
    task_ops.complete_escalated_task p k ⦃ r p' =>
      ∃ o, r = .Ok o ∧ ∃ i, ∃ hi : i < p'.tasks.val.length, p'.tasks.val[i].key = k ∧
        p'.tasks.val[i].state = .Completed ∧ p'.tasks.val[i].retry.attempts.val = 0 ∧
        p'.tasks.val[i].unclosed_issue_notified = false ⦄ :=
  spec_of_nofail_ok (complete_escalated_task_nofail p k) (fun ⟨_, _⟩ hx => complete_escalated_task_ok hex hesc hx)

/-! ### 直接入口 `on_merge_queue_entered`・`on_merge_queue_merged` は `Escalated` を動かさない（全正当性） -/

theorem transition_task_to_merged_escalated (p : repo_pool.RepoPool) (idx : Usize) (closed now)
    (out : transition_outcome.TransitionOutcome) (hi : idx.val < p.tasks.val.length)
    (hst : p.tasks.val[idx.val].state = .Escalated) (hl : out.events.val.length < Usize.max) :
    merge_queue.transition_task_to_merged p idx closed now out ⦃ p1 o1 =>
      p1 = p ∧ o1.events.val = out.events.val ++ [.ObservationIgnored (some p.tasks.val[idx.val].key)] ∧
        o1.effects = out.effects ⦄ := by
  unfold merge_queue.transition_task_to_merged
  step as ⟨t, ht⟩
  subst ht
  simp only [hst, bind_ok, Aeneas.Std.uncurry_apply_pair, ↓reduceIte]
  refine WP.spec_bind (push_event_spec _ _ hl) (fun o1 ho1 => ?_)
  obtain ⟨he, hf⟩ := ho1
  simp [he, hf]

theorem transition_task_to_merge_queue_escalated (p : repo_pool.RepoPool) (idx : Usize) (obs)
    (out : transition_outcome.TransitionOutcome) (hi : idx.val < p.tasks.val.length)
    (hst : p.tasks.val[idx.val].state = .Escalated) (hl : out.events.val.length < Usize.max) :
    merge_queue.transition_task_to_merge_queue p idx obs out ⦃ x =>
      x.1 = false ∧ x.2.1 = p ∧
        x.2.2.events.val = out.events.val ++ [.ObservationIgnored (some p.tasks.val[idx.val].key)] ∧
        x.2.2.effects = out.effects ⦄ := by
  unfold merge_queue.transition_task_to_merge_queue
  step as ⟨t, ht⟩
  subst ht
  simp only [hst, bind_ok, Aeneas.Std.uncurry_apply_pair, ↓reduceIte]
  refine WP.spec_bind (push_event_spec _ _ hl) (fun o1 ho1 => ?_)
  obtain ⟨he, hf⟩ := ho1
  simp [he, hf]

theorem is_stale_direct_queue_entry_nofail (t : task.Task) (o : timestamp_secs.TimestampSecs) :
    merge_queue.is_stale_direct_queue_entry t o ⦃ _ => True ⦄ := by
  unfold merge_queue.is_stale_direct_queue_entry
    timestamp_secs.TimestampSecs.Insts.CoreCmpPartialEqTimestampSecs.eq
  repeat' (first | exact is_same_second_regression_nofail _ _ | split | (step with ts_lt_nofail) | step | simp)

/-- `on_merge_queue_merged` は、PR で見つけたタスクが `Escalated` なら必ず `Ok(ObservationIgnored)` を返し、
プールを変えない。 -/
theorem escalated_ignores_merge_queue_merged (p : repo_pool.RepoPool) (pr : pr_number.PrNumber) (closed now)
    (j : Nat) (hj : findActiveByPr p.tasks.val pr = some j) (hjl : j < p.tasks.val.length)
    (hst : p.tasks.val[j].state = .Escalated) :
    merge_queue.on_merge_queue_merged p pr closed now ⦃ r p' =>
      p' = p ∧ IgnoredOutcome p.tasks.val[j].key r ⦄ := by
  unfold merge_queue.on_merge_queue_merged
  step with find_active_task_index_by_pr_spec as ⟨o, ho⟩
  cases o with
  | none => simp [hj] at ho
  | some idx =>
    simp only [Option.map_some, hj, Option.some.injEq] at ho
    subst ho
    simp only [transition_outcome.TransitionOutcome.empty, bind_ok]
    refine WP.spec_bind (transition_task_to_merged_escalated p idx closed now _ hjl hst (by simp; scalar_tac))
      (fun x hx => ?_)
    obtain ⟨p1, o1⟩ := x
    simp only [WP.uncurry'_pair] at hx
    obtain ⟨rfl, he, hf⟩ := hx
    simp only [Aeneas.Std.uncurry_apply_pair, WP.spec_ok, WP.uncurry'_pair]
    exact ⟨trivial, o1, rfl, by simpa using he, by rw [hf]; simp⟩

/-- `on_merge_queue_entered` は、PR で見つけたタスクが `Escalated` なら必ず `Ok(ObservationIgnored)` を返し、
プールを変えない（古い直接観測として無視する場合も同じ）。 -/
theorem escalated_ignores_merge_queue_entered (p : repo_pool.RepoPool) (pr : pr_number.PrNumber) (obs)
    (j : Nat) (hj : findActiveByPr p.tasks.val pr = some j) (hjl : j < p.tasks.val.length)
    (hst : p.tasks.val[j].state = .Escalated) :
    merge_queue.on_merge_queue_entered p pr obs ⦃ r p' =>
      p' = p ∧ IgnoredOutcome p.tasks.val[j].key r ⦄ := by
  unfold merge_queue.on_merge_queue_entered
  step with find_active_task_index_by_pr_spec as ⟨o, ho⟩
  cases o with
  | none => simp [hj] at ho
  | some idx =>
    simp only [Option.map_some, hj, Option.some.injEq] at ho
    subst ho
    simp only [transition_outcome.TransitionOutcome.empty, bind_ok]
    step as ⟨t, ht⟩
    subst ht
    refine WP.spec_bind (is_stale_direct_queue_entry_nofail _ _) (fun b _ => ?_)
    split
    · refine WP.spec_bind (push_event_spec _ _ (by simp; scalar_tac)) (fun o1 ho1 => ?_)
      obtain ⟨he, hf⟩ := ho1
      simp only [WP.spec_ok, WP.uncurry'_pair]
      exact ⟨trivial, o1, rfl, by simpa using he, by rw [hf]; simp⟩
    · refine WP.spec_bind (transition_task_to_merge_queue_escalated p idx obs _ hjl hst (by simp; scalar_tac))
        (fun x hx => ?_)
      obtain ⟨b1, p1, o1⟩ := x
      simp only at hx
      obtain ⟨rfl, rfl, he, hf⟩ := hx
      simp only [Aeneas.Std.uncurry_apply_pair, Bool.false_eq_true, ↓reduceIte, WP.spec_ok, WP.uncurry'_pair]
      exact ⟨trivial, o1, rfl, by simpa using he, by rw [hf]; simp⟩

end WorkstealDomainProofs

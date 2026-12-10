import WorkstealDomainProofs.Theorems.PoisonPill
import WorkstealDomainProofs.Theorems.StaleEpoch
import WorkstealDomainProofs.Theorems.Observation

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

/-- 受理の結論：キー `k` のタスクが `Escalated`・リースなしになり、原因 `reason` の `NotifyLieutenant` がある。 -/
def EscalatedConcl (k : task_key.TaskKey) (reason : escalation_reason.EscalationReason)
    (r : core.result.Result transition_outcome.TransitionOutcome domain_error.DomainError)
    (p' : repo_pool.RepoPool) : Prop :=
  ∃ o, r = .Ok o ∧
    (∃ i, ∃ hi : i < p'.tasks.val.length, p'.tasks.val[i].key = k ∧ p'.tasks.val[i].state = .Escalated ∧
      p'.tasks.val[i].active_lease = none) ∧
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
    EscalatedConcl k (externalReason c) r p' := by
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
        pool1.tasks.val[idx.val].active_lease = none := by
      split at hp1
      · rename_i hnl
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
        obtain ⟨rfl, rfl⟩ := hp1
        exact ⟨hi, hkey, hnl⟩
      · pmut hp1
        pstep hp1 as p2 hp2
        have ht2 := spec_of_eq_ok (release_worker_slot_tasks _ _) hp2
        pstep hp1 as out2 hout2
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
        obtain ⟨rfl, rfl⟩ := hp1
        simp only [ht2, alloc.vec.Vec.set_val_eq, List.length_set, List.getElem_set_self]
        exact ⟨hi, hkey, by simp⟩
    obtain ⟨hl1, hk1, hn1⟩ := hP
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
    refine ⟨o4, rfl, ⟨idx.val, by simp [alloc.vec.Vec.set_val_eq, hl1], ?_, ?_, ?_⟩, hmem⟩ <;>
      simp [alloc.vec.Vec.set_val_eq, hk1, hn1]

/-- 受理（全正当性）：`Completed`・`Escalated` 以外のタスクへの `escalate_task` は必ず成功し、タスクを `Escalated`・
リースなしにして、原因の `NotifyLieutenant` を生成する。 -/
theorem escalate_task_accepts (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (c : external_escalation_cause.ExternalEscalationCause) (hex : ∃ t ∈ p.tasks.val, t.key = k)
    (hnt : ∀ t ∈ p.tasks.val, t.key = k → t.state ≠ .Completed ∧ t.state ≠ .Escalated) :
    task_ops.escalate_task p k c ⦃ r p' => EscalatedConcl k (externalReason c) r p' ⦄ :=
  spec_of_nofail_ok (escalate_task_nofail p k c) (fun ⟨_, _⟩ hx => escalate_task_ok hex hnt hx)

/-- 受理（全正当性、`REQ-WS-025`）：禁止操作の要求を受けた `Completed`・`Escalated` 以外のタスクは、必ず
`Escalated`・リースなしになり、原因 `RestrictedAction a` の `NotifyLieutenant` が生成される。 -/
theorem restricted_action_escalated (p : repo_pool.RepoPool) (k : task_key.TaskKey)
    (a : restricted_action.RestrictedAction) (hex : ∃ t ∈ p.tasks.val, t.key = k)
    (hnt : ∀ t ∈ p.tasks.val, t.key = k → t.state ≠ .Completed ∧ t.state ≠ .Escalated) :
    task_ops.escalate_task p k (.RestrictedAction a) ⦃ r p' => EscalatedConcl k (.RestrictedAction a) r p' ⦄ :=
  escalate_task_accepts p k (.RestrictedAction a) hex hnt

/-! ### `Escalated` は観測で動かない（全正当性） -/

/-- 既存の `Escalated` のタスクへの Merge Queue 投入・マージ・脱落の観測は、必ず `Ok(ObservationIgnored)` を返し、
プールを変えない（Quint の `noRestrictedAutoActionInv` の Lean 側の裏付け）。 -/
theorem escalated_ignores_observation (pool : repo_pool.RepoPool) (k ek : task_key.TaskKey) (j : Nat)
    (obs : github_observation.GitHubObservation) (rp g now)
    (hkey : obs.task_key = some ek) (hj : findKey pool.tasks.val ek = some j)
    (hesc : ∀ hjl : j < pool.tasks.val.length, pool.tasks.val[j].state = .Escalated)
    (hobs : obs.observed_state = .InMergeQueue ∨ obs.observed_state = .Merged ∨
      ∃ reason, obs.observed_state = .Ejected reason) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' => p' = pool ∧ IgnoredOutcome ek r ⦄ := by
  obtain ⟨hjl, hjk⟩ := findKey_some hj
  refine apply_github_observation_existing hkey hj (fun idx hidx => ?_)
  subst hidx
  have hst := hesc hjl
  unfold merge_queue.apply_observation_to_existing
  step as ⟨t, ht⟩
  subst ht
  step with is_stale_observation_nofail as ⟨b⟩
  split
  · exact WP.spec_mono (ignored_spec _ _)
      (fun x hx => by obtain ⟨r, p'⟩ := x; simp only [WP.uncurry'_pair] at hx ⊢; exact ⟨hx.1, hjk ▸ hx.2⟩)
  simp only [taskState_eq_eq, bind_ok, hst]
  simp only [reduceCtorEq, decide_false, Bool.false_eq_true, ↓reduceIte]
  have hin : merge_queue.is_lifecycle_inapplicable pool.tasks.val[idx.val] obs.observed_state = ok true := by
    rcases hobs with h1 | h1 | ⟨reason, h1⟩ <;>
      simp [merge_queue.is_lifecycle_inapplicable, h1, hst, taskState_eq_eq, taskState_ne_eq]
  simp only [hin, bind_ok, ↓reduceIte]
  exact WP.spec_mono (ignored_spec _ _)
    (fun x hx => by obtain ⟨r, p'⟩ := x; simp only [WP.uncurry'_pair] at hx ⊢; exact ⟨hx.1, hjk ▸ hx.2⟩)

end WorkstealDomainProofs

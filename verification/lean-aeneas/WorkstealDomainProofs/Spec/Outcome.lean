import WorkstealDomainProofs.Basic
import WorkstealDomainProofs.Spec.VecOps

/-! 失敗加算・上限判定・遷移結果（`TransitionOutcome`）への追記の仕様。

定理 5 `poison_pill_escalated`（`apply_ejection_to_task`）の証明で使っている。ハートビート側の失敗遷移
`fault_worker_and_release` の証明（`Theorems/PoisonPill.lean`）でも使う。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem one_u8_val : (1#u8).val = 1 := by simp

@[step]
theorem saturating_increment_spec (a : attempt_count.AttemptCount) :
    attempt_count.AttemptCount.saturating_increment a ⦃ r => r.val = min 255 (a.val + 1) ⦄ := by
  unfold attempt_count.AttemptCount.saturating_increment
  have ha : a.val ≤ 255 := by scalar_tac
  simp only [lift, bind_ok]
  simp only [WP.spec_ok]
  show (BitVec.ofNat UScalarTy.U8.numBits (min (UScalar.max .U8) (a.val + (1#u8).val))).toNat = _
  rw [one_u8_val, BitVec.toNat_ofNat, UScalar.max_UScalarTy_U8_eq, U8.max_eq, UScalarTy.U8_numBits_eq]
  omega

@[step]
theorem reached_limit_spec (a : attempt_count.AttemptCount) (l : retry_limit.RetryLimit) :
    attempt_count.AttemptCount.reached_limit a l ⦃ b => b = decide (l.val ≤ a.val) ⦄ := by
  unfold attempt_count.AttemptCount.reached_limit retry_limit.RetryLimit.get
  simp [UScalar.le_equiv]

@[step]
theorem retry_policy_limit_spec (rp : retry_policy.RetryPolicy) :
    retry_policy.RetryPolicy.impl.limit rp ⦃ l => l = rp.limit ⦄ := by
  simp [retry_policy.RetryPolicy.impl.limit]

@[step]
theorem push_event_spec (o : transition_outcome.TransitionOutcome) (e : domain_event.DomainEvent)
    (h : o.events.val.length < Usize.max) :
    transition_outcome.TransitionOutcome.push_event o e ⦃ o' =>
      o'.events.val = o.events.val ++ [e] ∧ o'.effects = o.effects ⦄ := by
  unfold transition_outcome.TransitionOutcome.push_event
  step*

@[step]
theorem push_effect_spec (o : transition_outcome.TransitionOutcome) (e : domain_effect.DomainEffect)
    (h : o.effects.val.length < Usize.max) :
    transition_outcome.TransitionOutcome.push_effect o e ⦃ o' =>
      o'.effects.val = o.effects.val ++ [e] ∧ o'.events = o.events ⦄ := by
  unfold transition_outcome.TransitionOutcome.push_effect
  step*

set_option maxHeartbeats 800000 in
/-- 定理 5 `poison_pill_escalated`（Merge Queue 脱落）：失敗加算後の試行回数が上限に達すると、タスクは `Escalated`
となり、`NotifyLieutenant` が生成される。`on_merge_queue_ejected` と `apply_github_observation` の `Ejected`
観測が共有する失敗遷移 `apply_ejection_to_task` について示す。 -/
theorem poison_pill_escalated (pool : repo_pool.RepoPool) (ti : Std.Usize) (pr : pr_number.PrNumber)
    (reason : ejection_reason.EjectionReason) (rp : retry_policy.RetryPolicy)
    (now : timestamp_secs.TimestampSecs) (out : transition_outcome.TransitionOutcome)
    (hti : ti.val < pool.tasks.val.length)
    (hlim : rp.limit.val ≤ min 255 (pool.tasks.val[ti.val].retry.attempts.val + 1))
    (hev : out.events.val.length + 3 ≤ Usize.max) (hef : out.effects.val.length + 1 ≤ Usize.max) :
    merge_queue.apply_ejection_to_task pool ti pr reason rp now out ⦃ p' out' =>
      (∃ h : ti.val < p'.tasks.val.length, p'.tasks.val[ti.val].state = .Escalated) ∧
      ∃ a, a.val = min 255 (pool.tasks.val[ti.val].retry.attempts.val + 1) ∧
        domain_effect.DomainEffect.NotifyLieutenant pool.tasks.val[ti.val].key (some pr)
          (.PoisonPill a) (alloc.vec.Vec.new _) ∈ out'.effects.val ⦄ := by
  unfold merge_queue.apply_ejection_to_task
  step as ⟨t, ht⟩
  step as ⟨t1, back, ht1, hback⟩
  subst hback
  step as ⟨t2, ht2⟩
  step as ⟨attempts, hattempts⟩
  step as ⟨t3, back1, ht3, hback1⟩
  subst hback1
  step as ⟨t4, back2, ht4, hback2⟩
  subst hback2
  simp only [alloc.vec.Vec.set_val_eq, List.getElem_set_self] at ht2 ht3 ht4
  subst ht ht1 ht2 ht3 ht4
  step as ⟨o1, ho1, ho1'⟩
  step as ⟨rl, hrl⟩
  step as ⟨b, hb⟩
  have hbt : b = true := by
    subst hrl
    rw [hb, decide_eq_true_eq]
    simp only at hattempts
    omega
  simp only [hbt, ↓reduceIte]
  step as ⟨t5, back3, ht5, hback3⟩
  subst hback3
  step as ⟨t6, back4, ht6, hback4⟩
  subst hback4
  have hl1 : o1.events.val.length + 2 ≤ Usize.max := by rw [ho1]; simp; omega
  step as ⟨o2, ho2, ho2'⟩
  have hl2 : o2.events.val.length + 1 ≤ Usize.max := by rw [ho2]; simp; omega
  step as ⟨o3, ho3, ho3'⟩
  have hl3 : o3.effects.val.length + 1 ≤ Usize.max := by rw [ho3', ho2', ho1']; exact hef
  step as ⟨o4, ho4, ho4'⟩
  simp only [alloc.vec.Vec.set_val_eq, List.getElem_set_self] at ht5 ht6
  subst ht5 ht6
  refine ⟨⟨by simp [alloc.vec.Vec.set_val_eq, hti], by simp [alloc.vec.Vec.set_val_eq]⟩, attempts,
    by simpa using hattempts, ?_⟩
  rw [ho4]
  simp

end WorkstealDomainProofs

import WorkstealDomainProofs.Basic

/-! 失敗加算・上限判定・遷移結果（`TransitionOutcome`）への追記の仕様。

定理 5 `poison_pill_escalated` の部品であり、失敗遷移 `apply_ejection_to_task` / `fault_worker_and_release` 本体の
証明で使う。 -/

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

end WorkstealDomainProofs

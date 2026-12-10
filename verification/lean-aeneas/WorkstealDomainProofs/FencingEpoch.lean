import WorkstealDomain

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs.FencingEpoch

/-- `FencingEpoch::new(0)` always rejects zero with `DomainError::ZeroIdentifier`. -/
theorem fencing_epoch_new_zero_rejected :
    fencing_epoch.FencingEpoch.new 0#u64 =
      ok (core.result.Result.Err domain_error.DomainError.ZeroIdentifier) := by
  rfl

/-- `FencingEpoch::new(raw)` succeeds whenever `raw != 0`. -/
theorem fencing_epoch_new_positive (raw : Std.U64) (h : raw ≠ 0#u64) :
    fencing_epoch.FencingEpoch.new raw = ok (core.result.Result.Ok raw) := by
  unfold fencing_epoch.FencingEpoch.new
  simp [h]

/-- `FencingEpoch::checked_next` either increments strictly or returns `EpochOverflow`. -/
theorem fencing_epoch_checked_next_monotonic (e : fencing_epoch.FencingEpoch) :
    (∃ next,
      fencing_epoch.FencingEpoch.checked_next e = ok (core.result.Result.Ok next) ∧
      e.val < next.val) ∨
    fencing_epoch.FencingEpoch.checked_next e =
      ok (core.result.Result.Err domain_error.DomainError.EpochOverflow) := by
  unfold fencing_epoch.FencingEpoch.checked_next
  have hspec := U64.checked_add_bv_spec e 1#u64
  cases h : U64.checked_add e 1#u64 with
  | none =>
    right
    simp [lift]
  | some next =>
    left
    rw [h] at hspec
    refine ⟨next, ?_, ?_⟩
    · simp [lift]
    · have hval : next.val = e.val + (1#u64).val := hspec.2.1
      have hone : (1#u64).val = 1 := by decide
      omega

end WorkstealDomainProofs.FencingEpoch

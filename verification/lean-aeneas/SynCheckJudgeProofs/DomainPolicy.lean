import SynCheckJudge

/-! `domain_policy::judge_domain_construct` の判定表の健全性。 -/

open Aeneas Aeneas.Std Result
open syn_check_judge

namespace SynCheckJudgeProofs.DomainPolicy

open domain_policy

/-- `DomainProd`（Functional Core の本番コード）では制限対象の構文をすべて拒否する。 -/
theorem domain_prod_denies_all (k : DomainConstruct) :
    judge_domain_construct .DomainProd k = ok .Denied := by
  rfl

/-- テストコードでは制限対象の構文をすべて許可する。 -/
theorem test_code_allows_all (k : DomainConstruct) :
    judge_domain_construct .TestCode k = ok .Allowed := by
  rfl

/-- `ShellProd` が拒否するのは `#[allow(...)]` とパニック・未実装マクロに限られる。 -/
theorem shell_prod_denied_iff (k : DomainConstruct) :
    judge_domain_construct .ShellProd k = ok .Denied ↔
      k = .AllowAttribute ∨ k = .PanicOrIncomplete := by
  cases k <;> simp [judge_domain_construct]

/-- 判定は常に成功し、結果は `Allowed` か `Denied` のいずれかである（全域性）。 -/
theorem judge_domain_construct_total (s : PolicyScope) (k : DomainConstruct) :
    ∃ v, judge_domain_construct s k = ok v := by
  cases s <;> cases k <;> exact ⟨_, rfl⟩

/-- スコープの厳しさは `TestCode ⊑ ShellProd ⊑ DomainProd` の順に単調である。 -/
theorem scope_strictness_monotone (k : DomainConstruct) :
    (judge_domain_construct .TestCode k = ok .Denied →
        judge_domain_construct .ShellProd k = ok .Denied) ∧
      (judge_domain_construct .ShellProd k = ok .Denied →
        judge_domain_construct .DomainProd k = ok .Denied) := by
  cases k <;> simp [judge_domain_construct]

end SynCheckJudgeProofs.DomainPolicy

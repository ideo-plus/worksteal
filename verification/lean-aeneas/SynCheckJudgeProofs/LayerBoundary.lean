import SynCheckJudge

/-! `layer_boundary::judge_layer_boundary` の層境界判定の健全性。 -/

open Aeneas Aeneas.Std Result
open syn_check_judge

namespace SynCheckJudgeProofs.LayerBoundary

open layer_boundary

/-- ワークスペース内の層の順位（Core = 0、Runtime = 1、CLI = 2）。分類外の層は順位を持たない。 -/
def layerRank : CrateLayer → Option Nat
  | .Domain => some 0
  | .Runtime => some 1
  | .Cli => some 2
  | .Other => none

/-- 依存先の順位。`std` と外部クレートは層の順位を持たない。 -/
def depRank : TargetDependency → Option Nat
  | .Domain => some 0
  | .Runtime => some 1
  | .Cli => some 2
  | .Std => none
  | .ForbiddenExternal => none

/-- Functional Core が参照してよいのは Functional Core 自身だけである。 -/
theorem domain_only_domain (d : TargetDependency) :
    judge_layer_boundary .Domain d = ok .Allowed ↔ d = .Domain := by
  cases d <;> simp [judge_layer_boundary]

/-- Runtime 層が禁止される依存は CLI 層だけである。 -/
theorem runtime_forbidden_iff_cli (d : TargetDependency) :
    judge_layer_boundary .Runtime d = ok .Forbidden ↔ d = .Cli := by
  cases d <;> simp [judge_layer_boundary]

/-- 上位層への依存（Shell → Core の逆向き）は必ず禁止される。 -/
theorem no_upward_dependency (l : CrateLayer) (d : TargetDependency) (rl rd : Nat)
    (hl : layerRank l = some rl) (hd : depRank d = some rd) (h : rl < rd) :
    judge_layer_boundary l d = ok .Forbidden := by
  cases l <;> cases d <;> simp_all [layerRank, depRank, judge_layer_boundary]

/-- 判定は常に成功する（全域性）。 -/
theorem judge_layer_boundary_total (l : CrateLayer) (d : TargetDependency) :
    ∃ v, judge_layer_boundary l d = ok v := by
  cases l <;> cases d <;> exact ⟨_, rfl⟩

end SynCheckJudgeProofs.LayerBoundary

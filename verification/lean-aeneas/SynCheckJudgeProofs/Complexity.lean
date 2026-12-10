import SynCheckJudge

/-! `complexity::judge_complexity` の閾値判定の健全性。 -/

open Aeneas Aeneas.Std Result
open syn_check_judge

namespace SynCheckJudgeProofs.Complexity

open complexity

/-- 2 つの超過フラグから判定結果を決める参照仕様。 -/
def classify : Bool → Bool → ComplexityStatus
  | false, false => .Ok
  | true, false => .CyclomaticExceeded
  | false, true => .CognitiveExceeded
  | true, true => .BothExceeded

/-- 判定結果が McCabe 循環的複雑度の超過を含むか。 -/
def cycOver : ComplexityStatus → Bool
  | .CyclomaticExceeded | .BothExceeded => true
  | _ => false

/-- 判定結果が Sonar 認知的複雑度の超過を含むか。 -/
def cogOver : ComplexityStatus → Bool
  | .CognitiveExceeded | .BothExceeded => true
  | _ => false

/-- 判定は常に成功し、各指標が上限を厳密に超えたかどうかだけで結果が決まる。 -/
theorem judge_complexity_spec (c g : Std.U32) (th : ComplexityThresholds) :
    judge_complexity c g th =
      ok (classify (decide (th.max_cyclomatic.val < c.val)) (decide (th.max_cognitive.val < g.val))) := by
  unfold judge_complexity
  by_cases h1 : th.max_cyclomatic.val < c.val
  · have h1' : c > th.max_cyclomatic := by scalar_tac
    by_cases h2 : th.max_cognitive.val < g.val
    · have h2' : g > th.max_cognitive := by scalar_tac
      simp [classify, h1, h2, h1', h2']
    · have h2' : ¬ g > th.max_cognitive := by scalar_tac
      simp [classify, h1, h2, h1', h2']
  · have h1' : ¬ c > th.max_cyclomatic := by scalar_tac
    by_cases h2 : th.max_cognitive.val < g.val
    · have h2' : g > th.max_cognitive := by scalar_tac
      simp [classify, h1, h2, h1', h2']
    · have h2' : ¬ g > th.max_cognitive := by scalar_tac
      simp [classify, h1, h2, h1', h2']

/-- 閾値境界：両指標が上限以下のときに限り `Ok` を返す（誤拒否・誤許可がない）。 -/
theorem judge_complexity_ok_iff (c g : Std.U32) (th : ComplexityThresholds) :
    judge_complexity c g th = ok .Ok ↔
      c.val ≤ th.max_cyclomatic.val ∧ g.val ≤ th.max_cognitive.val := by
  rw [judge_complexity_spec]
  by_cases h1 : th.max_cyclomatic.val < c.val <;> by_cases h2 : th.max_cognitive.val < g.val <;>
    simp [classify, h1, h2]
  omega

/-- 上限ちょうどの値は超過として扱わない。 -/
theorem judge_complexity_at_threshold (th : ComplexityThresholds) :
    judge_complexity th.max_cyclomatic th.max_cognitive th = ok .Ok := by
  rw [judge_complexity_ok_iff]
  exact ⟨le_refl _, le_refl _⟩

/-- 循環的複雑度の超過判定は、計測値が上限を厳密に超えることと同値である。 -/
theorem cyc_over_iff (c g : Std.U32) (th : ComplexityThresholds) (s : ComplexityStatus)
    (h : judge_complexity c g th = ok s) : cycOver s = decide (th.max_cyclomatic.val < c.val) := by
  rw [judge_complexity_spec, ok.injEq] at h
  subst h
  by_cases h1 : th.max_cyclomatic.val < c.val <;> by_cases h2 : th.max_cognitive.val < g.val <;>
    simp [classify, cycOver, h1, h2]

/-- 認知的複雑度の超過判定は、計測値が上限を厳密に超えることと同値である。 -/
theorem cog_over_iff (c g : Std.U32) (th : ComplexityThresholds) (s : ComplexityStatus)
    (h : judge_complexity c g th = ok s) : cogOver s = decide (th.max_cognitive.val < g.val) := by
  rw [judge_complexity_spec, ok.injEq] at h
  subst h
  by_cases h1 : th.max_cyclomatic.val < c.val <;> by_cases h2 : th.max_cognitive.val < g.val <;>
    simp [classify, cogOver, h1, h2]

/-- 計測値について単調：指標が悪化しても、既に出ている超過判定は消えない。 -/
theorem judge_complexity_monotone_metrics (c c' g g' : Std.U32) (th : ComplexityThresholds)
    (s s' : ComplexityStatus) (hc : c.val ≤ c'.val) (hg : g.val ≤ g'.val)
    (h : judge_complexity c g th = ok s) (h' : judge_complexity c' g' th = ok s') :
    (cycOver s = true → cycOver s' = true) ∧ (cogOver s = true → cogOver s' = true) := by
  rw [cyc_over_iff c g th s h, cyc_over_iff c' g' th s' h', cog_over_iff c g th s h,
    cog_over_iff c' g' th s' h']
  simp only [decide_eq_true_eq]
  exact ⟨fun h1 => by omega, fun h1 => by omega⟩

/-- 閾値について反単調：上限を引き上げても、新たな超過判定は生じない。 -/
theorem judge_complexity_antitone_thresholds (c g : Std.U32) (th th' : ComplexityThresholds)
    (s s' : ComplexityStatus) (hc : th.max_cyclomatic.val ≤ th'.max_cyclomatic.val)
    (hg : th.max_cognitive.val ≤ th'.max_cognitive.val)
    (h : judge_complexity c g th = ok s) (h' : judge_complexity c g th' = ok s') :
    (cycOver s' = true → cycOver s = true) ∧ (cogOver s' = true → cogOver s = true) := by
  rw [cyc_over_iff c g th s h, cyc_over_iff c g th' s' h', cog_over_iff c g th s h,
    cog_over_iff c g th' s' h']
  simp only [decide_eq_true_eq]
  exact ⟨fun h1 => by omega, fun h1 => by omega⟩

end SynCheckJudgeProofs.Complexity

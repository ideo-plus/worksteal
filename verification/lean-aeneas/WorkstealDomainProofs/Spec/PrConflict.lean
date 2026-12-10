import WorkstealDomainProofs.Invariant.WellFormed

/-! PR 衝突検査 `has_active_pr_conflict` と関連する小関数の仕様。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs


@[step]
theorem is_active_spec (t : task.Task) : task.Task.is_active t ⦃ b => b = isActive t.state ⦄ := by
  unfold task.Task.is_active
  cases h : t.state <;> simp [isActive]

@[step]
theorem option_pr_eq_spec (a : Option pr_number.PrNumber) (b : pr_number.PrNumber) :
    pool_queries.option_pr_eq a b ⦃ r => r = decide (a = some b) ⦄ := by
  unfold pool_queries.option_pr_eq pr_number.PrNumber.get
  cases a with
  | none => simp
  | some p => simp [UScalar.eq_equiv]

/-- 位置 `j` から始まる列で、無視位置 `ign` 以外に PR `pr` を持つアクティブなタスクがあるか（参照仕様）。 -/
def prConflictFrom (pr : pr_number.PrNumber) (ign : Option Nat) : List task.Task → Nat → Bool
  | [], _ => false
  | t :: ts, j =>
    (decide (ign ≠ some j) && isActive t.state && decide (t.pr_number = some pr)) || prConflictFrom pr ign ts (j + 1)

-- 生成コードの分岐数が場合ごとに異なるため、`<;>` で残余ゴールを一括処理する（この定理に限り様式リンタを外す）。
set_option linter.unnecessarySeqFocus false in
set_option linter.unusedTactic false in
set_option linter.unreachableTactic false in
theorem has_active_pr_conflict_loop_spec (pool : repo_pool.RepoPool) (pr : pr_number.PrNumber)
    (ign : Option Std.Usize) (i : Std.Usize) :
    pool_queries.has_active_pr_conflict_loop pool pr ign i ⦃ b =>
      b = prConflictFrom pr (ign.map (·.val)) (pool.tasks.val.drop i.val) i.val ⦄ := by
  unfold pool_queries.has_active_pr_conflict_loop
  by_cases hlt : i.val < pool.tasks.val.length
  · have hdrop : pool.tasks.val.drop i.val = pool.tasks.val[i.val] :: pool.tasks.val.drop (i.val + 1) :=
      List.drop_eq_getElem_cons hlt
    have hc : i < alloc.vec.Vec.len pool.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    clear hc
    rw [hdrop]
    split
    · simp only [bind_ok, Bool.false_eq_true, ↓reduceIte]
      step*
      all_goals simp_all [prConflictFrom] <;> first | tauto | (intro h; simp_all)
    · simp only [bind_ok]
      step*
      all_goals simp_all [prConflictFrom, UScalar.eq_equiv] <;> first | tauto | (intro h; simp_all)
  · have hc : ¬ i < alloc.vec.Vec.len pool.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : pool.tasks.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this, prConflictFrom]
termination_by pool.tasks.val.length - i.val
decreasing_by all_goals scalar_decr_tac

end WorkstealDomainProofs

namespace WorkstealDomainProofs

@[step]
theorem has_active_pr_conflict_spec (pool : repo_pool.RepoPool) (pr : pr_number.PrNumber)
    (ign : Option Std.Usize) :
    pool_queries.has_active_pr_conflict pool pr ign ⦃ b =>
      b = prConflictFrom pr (ign.map (·.val)) pool.tasks.val 0 ⦄ := by
  unfold pool_queries.has_active_pr_conflict
  step with has_active_pr_conflict_loop_spec as ⟨b, hb⟩
  simpa using hb

/-- 無視位置以外に PR `pr` を持つアクティブなタスクがあれば、参照仕様は衝突を報告する。 -/
theorem prConflictFrom_of_mem (pr : pr_number.PrNumber) (ign : Option Nat) (l : List task.Task) (s d : Nat)
    (t : task.Task) (ht : l[d]? = some t) (hign : ign ≠ some (s + d)) (hact : isActive t.state = true)
    (hpr : t.pr_number = some pr) : prConflictFrom pr ign l s = true := by
  induction l generalizing s d with
  | nil => simp at ht
  | cons x xs ih =>
    cases d with
    | zero =>
      simp only [List.getElem?_cons_zero, Option.some.injEq] at ht
      subst ht
      simp only [Nat.add_zero] at hign
      simp [prConflictFrom, hact, hpr, hign]
    | succ d =>
      simp only [List.getElem?_cons_succ] at ht
      have := ih (s + 1) d ht (by rw [Nat.add_right_comm, Nat.add_assoc]; simpa [Nat.add_comm 1 d] using hign)
      simp [prConflictFrom, this]

end WorkstealDomainProofs

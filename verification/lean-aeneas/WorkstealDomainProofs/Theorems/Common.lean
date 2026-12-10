import WorkstealDomainProofs.Preservation.Reach
import WorkstealDomainProofs.Spec.Outcome
import WorkstealDomainProofs.Theorems.StaleEpoch

/-! 定理 4・6・7 の共通定義と、衝突検査の完全性（衝突があれば検査は真を返す）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- Issue 番号の生の値の列（正規化前でもよい。正規化は所属を保つ）。 -/
def rawIssues (v : alloc.vec.Vec issue_number.IssueNumber) : List Nat := v.val.map (·.val)

/-- 位置 `ign` 以外に、Issue 列 `l` と共通要素を持つアクティブなタスクがある。 -/
def IssueConflictWith (pool : repo_pool.RepoPool) (l : List Nat) (ign : Option Nat) : Prop :=
  ∃ i t, pool.tasks.val[i]? = some t ∧ ign ≠ some i ∧ isActive t.state = true ∧
    ∃ x ∈ l, x ∈ issuesN t.linked_issues

/-- 位置 `ign` 以外に、PR `pr` を持つアクティブなタスクがある。 -/
def PrConflictWith (pool : repo_pool.RepoPool) (pr : pr_number.PrNumber) (ign : Option Nat) : Prop :=
  ∃ i t, pool.tasks.val[i]? = some t ∧ ign ≠ some i ∧ isActive t.state = true ∧ t.pr_number = some pr

/-- 既存タスクへの観測が「無視」で終わった結果。 -/
def IgnoredOutcome (k : task_key.TaskKey)
    (r : core.result.Result transition_outcome.TransitionOutcome domain_error.DomainError) : Prop :=
  ∃ o, r = .Ok o ∧ o.events.val = [domain_event.DomainEvent.ObservationIgnored (some k)] ∧ o.effects.val = []

/-- アクティブなタスク間の Issue 排他性。 -/
def IssueDisjoint (p : repo_pool.RepoPool) : Prop :=
  p.tasks.val.Pairwise fun t1 t2 => isActive t1.state = true → isActive t2.state = true →
    (issuesN t1.linked_issues).Disjoint (issuesN t2.linked_issues)

/-- アクティブなタスク間の PR 一意性。 -/
def PrUnique (p : repo_pool.RepoPool) : Prop :=
  p.tasks.val.Pairwise fun t1 t2 => isActive t1.state = true → isActive t2.state = true →
    ∀ n, t1.pr_number = some n → t2.pr_number ≠ some n

/-- Issue 衝突検査の完全性：整列済みの列について、無視位置以外のアクティブなタスクと共通要素があれば真を返す。 -/
theorem issue_conflict_true {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e)
    (L : Slice issue_number.IssueNumber) (hL : SortedNodup (nv L.val)) (ign : Option Usize)
    (hc : IssueConflictWith p (nv L.val) (ign.map (·.val))) {b : Bool}
    (hb : pool_queries.has_active_issue_conflict p L ign = ok b) : b = true := by
  obtain ⟨i, t, hit, hign, hact, x, hxL, hxt⟩ := hc
  obtain ⟨hi, rfl⟩ : ∃ hi : i < p.tasks.val.length, p.tasks.val[i] = t := by
    obtain ⟨hi, he⟩ := List.getElem?_eq_some_iff.mp hit
    exact ⟨hi, he⟩
  unfold pool_queries.has_active_issue_conflict at hb
  pstep hb as em hem
  split at hb
  · rename_i hemp
    simp only [core.slice.Slice.is_empty, ok_eq_ok_iff] at hem
    subst hem
    have : L.val = [] := List.eq_nil_of_length_eq_zero (by simpa using hemp)
    simp [nv, this] at hxL
  · cases b with
    | true => rfl
    | false =>
      have := has_active_issue_conflict_loop_ok p L ign 0#usize hL (fun t ht => h.linked_sorted t ht) hb
        i hi (by simp) hign hact
      exact absurd hxL (this hxt)

/-- PR 衝突検査の完全性。 -/
theorem pr_conflict_true {p : repo_pool.RepoPool} {pr : pr_number.PrNumber} {ign : Option Usize}
    (hc : PrConflictWith p pr (ign.map (·.val))) {b : Bool}
    (hb : pool_queries.has_active_pr_conflict p pr ign = ok b) : b = true := by
  obtain ⟨i, t, hit, hign, hact, hpr⟩ := hc
  have hb' := spec_of_eq_ok (has_active_pr_conflict_spec p pr ign) hb
  rw [hb']
  exact prConflictFrom_of_mem pr _ _ 0 i t hit (by simpa using hign) hact hpr

/-- 空の結果へ「無視」のイベントを 1 件積んだ結果。 -/
theorem ignored_outcome_of {k : task_key.TaskKey} {out o1 : transition_outcome.TransitionOutcome}
    (hout : transition_outcome.TransitionOutcome.empty = ok out)
    (ho1 : transition_outcome.TransitionOutcome.push_event out
      (domain_event.DomainEvent.ObservationIgnored (some k)) = ok o1) :
    IgnoredOutcome k (.Ok o1) := by
  unfold transition_outcome.TransitionOutcome.empty at hout
  simp only [ok_eq_ok_iff] at hout
  subst hout
  obtain ⟨he, hf⟩ := spec_of_eq_ok (push_event_spec _ _ (by simp; scalar_tac)) ho1
  exact ⟨o1, rfl, by simpa using he, by rw [hf]; simp⟩

end WorkstealDomainProofs

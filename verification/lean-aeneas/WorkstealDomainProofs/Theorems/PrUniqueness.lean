import WorkstealDomainProofs.Spec.Queries
import WorkstealDomainProofs.Spec.PrConflict

/-! 定理 7 `pr_uniqueness_preserved`（拒否側）：別のアクティブなタスクが保持する PR への紐付けは
`PrAlreadyLinked` で拒否し、プールを変更しない（`REQ-WS-034`）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- `link_pr_to_task` は、対象タスク以外のアクティブなタスクが既に持つ PR の紐付けを拒否する。 -/
theorem pr_uniqueness_rejects_link (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (pr : pr_number.PrNumber) (j : Nat) (hj : findKey pool.tasks.val k = some j)
    (hconf : ∃ i t, pool.tasks.val[i]? = some t ∧ i ≠ j ∧ isActive t.state = true ∧ t.pr_number = some pr) :
    task_ops.link_pr_to_task pool k pr ⦃ r p' => r = .Err .PrAlreadyLinked ∧ p' = pool ⦄ := by
  obtain ⟨i, t, ht, hij, hact, hpr⟩ := hconf
  unfold task_ops.link_pr_to_task
  step as ⟨o, ho⟩
  cases o with
  | none => simp [hj] at ho
  | some idx =>
    have hidx : idx.val = j := by simpa [hj] using ho
    step as ⟨b, hb⟩
    have hb' : b = true := by
      rw [hb]
      exact prConflictFrom_of_mem pr _ _ 0 i t ht (by simp [hidx]; omega) hact hpr
    simp [hb']

end WorkstealDomainProofs

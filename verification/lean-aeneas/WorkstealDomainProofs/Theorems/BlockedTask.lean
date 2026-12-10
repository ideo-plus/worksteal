import WorkstealDomainProofs.Invariant.WellFormed

/-! 定理 4 `blocked_task_never_assigned`（状態の性質）：未解決の外部依存（`blocked_by_issues`）を 1 件でも
持つタスクは `Assigned` でない（`REQ-WS-008`、`REQ-WS-035`）。

`blocked_by_issues` は GitHub 上で未 `CLOSED` かつ `linked_issues` 外の依存だけを表す（`filter_internal_blockers`
と Shell が渡す観測で正規化される）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem blocked_task_never_assigned {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) : ∀ t ∈ p.tasks.val, t.blocked_by_issues.val ≠ [] → t.state ≠ .Assigned :=
  fun t ht hb ha => hb (h.assigned_unblocked t ht ha)

end WorkstealDomainProofs

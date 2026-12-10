import WorkstealDomainProofs.Theorems.NoDoubleAssignment
import WorkstealDomainProofs.Theorems.WorkerCap
import WorkstealDomainProofs.Theorems.BlockedTask
import WorkstealDomainProofs.Theorems.IssueDisjointness
import WorkstealDomainProofs.Theorems.PrUniqueness

/-! 状態の性質である定理 1・2 (i)・4・6・7 の「任意の到達可能状態」版。

`reachable_wellFormed` により、`RepoPool::new` から公開 29 遷移の成功ステップ（と共有 `next_epoch` の前進）だけで
到達できる状態はすべて `WellFormed` を満たす。各定理は `WellFormed` を仮定した状態の性質なので、そのまま移る。
定理 3（`stale_epoch_rejected*`）は `WellFormed` を仮定しない無条件の定理なので、到達可能状態版は置かない。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 定理 1（到達可能状態）：同じタスクを担当する稼働スロットは高々 1 つ。 -/
theorem no_double_assignment_reachable {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (hr : Reachable p e) (k : task_key.TaskKey) :
    (p.slots.val.filter fun s => isLeased s.state && decide (s.current_task = some k)).length ≤ 1 :=
  no_double_assignment (reachable_wellFormed hr) k

/-- 定理 1（到達可能状態）：同じタスクキーの有効リースは高々 1 つ。 -/
theorem no_double_lease_reachable {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (hr : Reachable p e) (k : task_key.TaskKey) :
    (p.tasks.val.filter fun t => decide (t.key = k) && t.active_lease.isSome).length ≤ 1 :=
  no_double_lease (reachable_wellFormed hr) k

/-- 定理 2 (i)（到達可能状態）：稼働中ワーカー数は `max_workers` 以下。 -/
theorem repo_worker_cap_reachable {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (hr : Reachable p e) : repo_pool.RepoPool.busy_count p ⦃ n => n.val ≤ p.max_workers.val ⦄ :=
  repo_worker_cap_preserved (reachable_wellFormed hr)

/-- 定理 4（到達可能状態）：未解決依存を持つタスクは `Assigned` でない。 -/
theorem blocked_task_never_assigned_reachable {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (hr : Reachable p e) : ∀ t ∈ p.tasks.val, t.blocked_by_issues.val ≠ [] → t.state ≠ .Assigned :=
  blocked_task_never_assigned (reachable_wellFormed hr)

/-- 定理 4（一括割当）：`schedule_and_steal` が `Assigned` にしたタスクは、遷移前に未解決依存を持たない。 -/
theorem schedule_and_steal_assigns_only_unblocked {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    {hb gp now r} (h : WellFormed p e) (hx : scheduling.schedule_and_steal p hb gp e now = ok (r, p', e')) :
    ∀ i (hi : i < p.tasks.val.length) (hi' : i < p'.tasks.val.length),
      p'.tasks.val[i].state = .Assigned → p.tasks.val[i].blocked_by_issues.val = [] :=
  let hf := wf_schedule_and_steal_frame h hx
  assigned_only_unblocked_of hf.1 hf.2.blocked

/-- 定理 6（到達可能状態）：アクティブなタスク間で Issue は交わらない。 -/
theorem issue_disjointness_reachable {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (hr : Reachable p e) : IssueDisjoint p :=
  (reachable_wellFormed hr).issue_disjoint

/-- 定理 7（到達可能状態）：アクティブなタスク間で PR は一意。 -/
theorem pr_uniqueness_reachable {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (hr : Reachable p e) : PrUnique p :=
  (reachable_wellFormed hr).pr_unique

end WorkstealDomainProofs

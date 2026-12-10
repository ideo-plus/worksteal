import WorkstealDomainProofs.Invariant.WellFormed

/-! 定理 1 `no_double_assignment`：同じタスクを担当する稼働中ワーカーは高々 1 つで、
同じタスクのリースも高々 1 つである（`REQ-WS-014`）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 二重割当 0：`WellFormed` な状態では、タスク `k` を担当する稼働中スロットは高々 1 つ。 -/
theorem no_double_assignment {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (k : task_key.TaskKey) :
    (p.slots.val.filter fun s => isLeased s.state && decide (s.current_task = some k)).length ≤ 1 := by
  apply filter_length_le_one_of_nodup p.slots.val (·.worker_key) _ h.worker_keys_nodup
  intro s1 hs1 s2 hs2 hP1 hP2
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hP1 hP2
  obtain ⟨_, t1, ht1, hk1, l1, hl1, hw1⟩ := h.slot_to_lease s1 hs1 k hP1.2
  obtain ⟨_, t2, ht2, hk2, l2, hl2, hw2⟩ := h.slot_to_lease s2 hs2 k hP2.2
  have ht : t1 = t2 := List.inj_on_of_nodup_map h.task_keys_nodup ht1 ht2 (by rw [hk1, hk2])
  subst ht
  rw [hl1] at hl2
  cases hl2
  rw [← hw1, ← hw2]

/-- 同じ `TaskKey` を持つタスク（したがって有効リース）は高々 1 つ。 -/
theorem no_double_lease {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (k : task_key.TaskKey) :
    (p.tasks.val.filter fun t => decide (t.key = k) && t.active_lease.isSome).length ≤ 1 := by
  apply filter_length_le_one_of_nodup p.tasks.val (·.key) _ h.task_keys_nodup
  intro t1 _ t2 _ hP1 hP2
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hP1 hP2
  rw [hP1.1, hP2.1]

end WorkstealDomainProofs

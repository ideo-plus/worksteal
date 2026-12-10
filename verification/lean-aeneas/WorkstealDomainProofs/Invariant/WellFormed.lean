import WorkstealDomainProofs.Basic

/-! 帰納不変条件 `WellFormed`（`docs/design/domain-and-crates.md` §3.1 と抽出モデルの実型に整合）。

`next_epoch` は `SchedulerState` 側の値なので 2 引数の述語とする。リースを保持するスロットは
`Busy` と `Draining`（一時停止中）の両方である。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- アクティブ（`Completed` 以外）なタスク状態か。 -/
def isActive : task_state.TaskState → Bool
  | .Completed => false
  | _ => true

/-- リースを保持しうる稼働中スロット状態（`Busy` / `Draining`）か。 -/
def isLeased : worker_slot_state.WorkerSlotState → Bool
  | .Busy | .Draining => true
  | .Idle | .Faulted => false

/-- Issue 番号列を自然数列へ写す。 -/
def issuesN (v : alloc.vec.Vec issue_number.IssueNumber) : List Nat := v.val.map (·.val)

/-- 狭義昇順（重複なし・整列済み）。 -/
def SortedNodup (l : List Nat) : Prop := l.Pairwise (· < ·)

/-- 帰納不変条件。 -/
structure WellFormed (p : repo_pool.RepoPool) (nextEpoch : fencing_epoch.FencingEpoch) : Prop where
  /-- 条件 1：`TaskKey` は互いに重複しない。 -/
  task_keys_nodup : (p.tasks.val.map (·.key)).Nodup
  /-- 条件 1：`WorkerKey` は互いに重複しない。 -/
  worker_keys_nodup : (p.slots.val.map (·.worker_key)).Nodup
  /-- 条件 2：スロット数は `max_workers` 以下。 -/
  slots_le_cap : p.slots.val.length ≤ p.max_workers.val
  /-- 条件 3：`Assigned` であることとリースを持つことは同値。 -/
  assigned_iff_lease : ∀ t ∈ p.tasks.val, t.state = .Assigned ↔ t.active_lease.isSome
  /-- 条件 4（タスク → スロット）：リースの持ち主のスロットが稼働中で当該タスクを担当している。 -/
  lease_to_slot : ∀ t ∈ p.tasks.val, ∀ l, t.active_lease = some l →
    l.task_key = t.key ∧
      ∃ s ∈ p.slots.val, s.worker_key = l.worker_key ∧ isLeased s.state ∧ s.current_task = some t.key
  /-- 条件 4（スロット → タスク）：担当中のスロットは稼働中で、担当タスクがそのスロットのリースを持つ。 -/
  slot_to_lease : ∀ s ∈ p.slots.val, ∀ k, s.current_task = some k →
    isLeased s.state ∧
      ∃ t ∈ p.tasks.val, t.key = k ∧ ∃ l, t.active_lease = some l ∧ l.worker_key = s.worker_key
  /-- 条件 4：稼働中のスロットは必ず担当タスクを持つ。 -/
  leased_has_task : ∀ s ∈ p.slots.val, isLeased s.state = true → s.current_task.isSome
  /-- 条件 5：有効リースの epoch は `nextEpoch` より小さい。 -/
  epochs_lt_next : ∀ t ∈ p.tasks.val, ∀ l, t.active_lease = some l → l.epoch.val < nextEpoch.val
  /-- 条件 5：有効リースの epoch は互いに異なる。 -/
  epochs_nodup : ((p.tasks.val.filterMap (·.active_lease)).map (·.epoch)).Nodup
  /-- 条件 6：`linked_issues` は狭義昇順。 -/
  linked_sorted : ∀ t ∈ p.tasks.val, SortedNodup (issuesN t.linked_issues)
  /-- 条件 6：`blocked_by_issues` は狭義昇順。 -/
  blocked_sorted : ∀ t ∈ p.tasks.val, SortedNodup (issuesN t.blocked_by_issues)
  /-- 条件 6：`blocked_by_issues` と `linked_issues` は交わらない（自己依存なし）。 -/
  blocked_disj_linked : ∀ t ∈ p.tasks.val, (issuesN t.blocked_by_issues).Disjoint (issuesN t.linked_issues)
  /-- 追加条件：`Assigned` のタスクは未解決依存を持たない。 -/
  assigned_unblocked : ∀ t ∈ p.tasks.val, t.state = .Assigned → t.blocked_by_issues.val = []
  /-- 条件 7：異なるアクティブタスクの `linked_issues` は交わらない。 -/
  issue_disjoint : p.tasks.val.Pairwise fun t1 t2 =>
    isActive t1.state = true → isActive t2.state = true →
      (issuesN t1.linked_issues).Disjoint (issuesN t2.linked_issues)
  /-- 条件 8：異なるアクティブタスクは同じ PR を持たない。 -/
  pr_unique : p.tasks.val.Pairwise fun t1 t2 =>
    isActive t1.state = true → isActive t2.state = true →
      ∀ n, t1.pr_number = some n → t2.pr_number ≠ some n

/-- 重複のない写像で、条件を満たす要素どうしの像が常に等しければ、条件を満たす要素は高々 1 つ。 -/
theorem filter_length_le_one_of_nodup {α β : Type _} (l : List α) (f : α → β) (P : α → Bool)
    (hnd : (l.map f).Nodup) (hconst : ∀ x ∈ l, ∀ y ∈ l, P x = true → P y = true → f x = f y) :
    (l.filter P).length ≤ 1 := by
  induction l with
  | nil => simp
  | cons a rest ih =>
    rw [List.map_cons, List.nodup_cons] at hnd
    have ih' := ih hnd.2 (fun x hx y hy => hconst x (by simp [hx]) y (by simp [hy]))
    by_cases hPa : P a = true
    · rw [List.filter_cons_of_pos hPa]
      have hnone : rest.filter P = [] := by
        rw [List.filter_eq_nil_iff]
        intro x hx hPx
        apply hnd.1
        rw [hconst a (by simp) x (by simp [hx]) hPa hPx]
        exact List.mem_map_of_mem hx
      simp [hnone]
    · rw [List.filter_cons_of_neg hPa]
      exact ih'

end WorkstealDomainProofs

namespace WorkstealDomainProofs

/-- 初期状態：`RepoPool::new` が返すプールは、任意の `next_epoch` について `WellFormed` を満たす
（`WellFormed` が充足可能であることの証拠）。 -/
theorem wellFormed_new (rk : repo_key.RepoKey) (mw : max_workers.MaxWorkers) (e : fencing_epoch.FencingEpoch) :
    repo_pool.RepoPool.new rk mw ⦃ p => WellFormed p e ⦄ := by
  unfold repo_pool.RepoPool.new global_priority_queue.GlobalPriorityQueue.new
  simp only [bind_ok, WP.spec_ok]
  constructor <;> simp [alloc.vec.Vec.new]

/-- 証人用のタスクキー。 -/
def witnessKey : task_key.TaskKey := { hi := 0#u64, lo := 1#u64 }

/-- 証人用のリース（ワーカー 1、epoch 1）。 -/
def witnessLease : lease.Lease :=
  { worker_key := 1#u32, task_key := witnessKey, epoch := 1#u64, effective_activity_at := 0#u64,
    grace_deadline := none }

/-- 証人用の `Assigned` タスク（Issue 1 と PR 10 を持ち、未解決依存なし）。 -/
def witnessTask : task.Task :=
  { key := witnessKey, linked_issues := alloc.vec.Vec.from [1#u64] (by scalar_tac), parent_issue := none,
    pr_number := some 10#u64, blocked_by_issues := alloc.vec.Vec.from [] (by scalar_tac),
    state := .Assigned, priority := .Normal, override_priority := none, excluded_locally := false,
    excluded_by_label := false, pr_updated_at := none, pr_merged_at := none, unclosed_issue_notified := false,
    active_lease := some witnessLease, retry := { attempts := 0#u8, next_retry_at := none },
    last_webhook_observed_at := none, last_github_updated_at := none, last_observed_github_state := none }

/-- 証人用の稼働スロット（ワーカー 1 が `witnessTask` を担当）。 -/
def witnessSlot : worker_slot.WorkerSlot :=
  { worker_key := 1#u32, state := .Busy, current_task := some witnessKey,
    local_deque := { entries := alloc.vec.Vec.from [] (by scalar_tac) } }

/-- 証人用のプール（上限 2、稼働スロット 1、`Assigned` タスク 1）。 -/
def witnessPool : repo_pool.RepoPool :=
  { repo_key := 1#u32, max_workers := 2#u16, slots := alloc.vec.Vec.from [witnessSlot] (by scalar_tac),
    global_queue := { entries := alloc.vec.Vec.from [] (by scalar_tac) },
    tasks := alloc.vec.Vec.from [witnessTask] (by scalar_tac), paused := false }

/-- 非空の証人：`Assigned` タスク・有効リース・稼働スロットを同時に持つプールで `WellFormed` が成り立つ
（条件 3〜5 が同時に満たせることの証拠）。 -/
theorem wellFormed_witness : WellFormed witnessPool 2#u64 := by
  constructor <;>
    simp [witnessPool, witnessTask, witnessSlot, witnessLease, witnessKey, alloc.vec.Vec.from_val, isLeased,
      issuesN, SortedNodup]

end WorkstealDomainProofs

import WorkstealDomainProofs.Invariant.WellFormed

/-! `WellFormed` が読む値だけを取り出した「核」と、核の上で言い直した不変条件 `WFCore`。

`WellFormed` は `global_queue`・`local_deque`・`paused`・優先度・除外フラグ・再試行・各種時刻・リースの活動時刻を
読まない。したがって、タスク列とスロット列の核が等しく `max_workers` が等しければ、`WellFormed` はそのまま移る
（`wellFormed_congr`）。キューだけを変える遷移の保存は、核が変わらないことを示すだけで閉じる。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- リースの核（ワーカー・タスク・epoch）。 -/
structure LCore where
  wk : worker_key.WorkerKey
  tk : task_key.TaskKey
  epoch : fencing_epoch.FencingEpoch
deriving DecidableEq

def leaseCore (l : lease.Lease) : LCore := ⟨l.worker_key, l.task_key, l.epoch⟩

/-- タスクの核。 -/
structure TCore where
  key : task_key.TaskKey
  linked : List Nat
  blocked : List Nat
  state : task_state.TaskState
  pr : Option pr_number.PrNumber
  lease : Option LCore

def taskCore (t : task.Task) : TCore :=
  ⟨t.key, issuesN t.linked_issues, issuesN t.blocked_by_issues, t.state, t.pr_number, t.active_lease.map leaseCore⟩

/-- スロットの核（状態はリース保持の有無だけを見る）。 -/
structure SCore where
  wk : worker_key.WorkerKey
  leased : Bool
  cur : Option task_key.TaskKey

def slotCore (s : worker_slot.WorkerSlot) : SCore := ⟨s.worker_key, isLeased s.state, s.current_task⟩

/-- 核の上の `WellFormed`。欄は `WellFormed` と 1 対 1 に対応する。 -/
structure WFCore (ts : List TCore) (ss : List SCore) (m e : Nat) : Prop where
  task_keys_nodup : (ts.map (·.key)).Nodup
  worker_keys_nodup : (ss.map (·.wk)).Nodup
  slots_le_cap : ss.length ≤ m
  assigned_iff_lease : ∀ t ∈ ts, t.state = .Assigned ↔ t.lease.isSome
  lease_to_slot : ∀ t ∈ ts, ∀ l, t.lease = some l →
    l.tk = t.key ∧ ∃ s ∈ ss, s.wk = l.wk ∧ s.leased = true ∧ s.cur = some t.key
  slot_to_lease : ∀ s ∈ ss, ∀ k, s.cur = some k →
    s.leased = true ∧ ∃ t ∈ ts, t.key = k ∧ ∃ l, t.lease = some l ∧ l.wk = s.wk
  leased_has_task : ∀ s ∈ ss, s.leased = true → s.cur.isSome
  epochs_lt_next : ∀ t ∈ ts, ∀ l, t.lease = some l → l.epoch.val < e
  epochs_nodup : ((ts.filterMap (·.lease)).map (·.epoch)).Nodup
  linked_sorted : ∀ t ∈ ts, SortedNodup t.linked
  blocked_sorted : ∀ t ∈ ts, SortedNodup t.blocked
  blocked_disj_linked : ∀ t ∈ ts, t.blocked.Disjoint t.linked
  assigned_unblocked : ∀ t ∈ ts, t.state = .Assigned → t.blocked = []
  issue_disjoint : ts.Pairwise fun a b =>
    isActive a.state = true → isActive b.state = true → a.linked.Disjoint b.linked
  pr_unique : ts.Pairwise fun a b =>
    isActive a.state = true → isActive b.state = true → ∀ n, a.pr = some n → b.pr ≠ some n

def tasksCore (p : repo_pool.RepoPool) : List TCore := p.tasks.val.map taskCore
def slotsCore (p : repo_pool.RepoPool) : List SCore := p.slots.val.map slotCore

theorem epochs_core (l : List task.Task) :
    ((l.map taskCore).filterMap (·.lease)).map (·.epoch) = (l.filterMap (·.active_lease)).map (·.epoch) := by
  induction l with
  | nil => rfl
  | cons t ts ih =>
    cases h : t.active_lease <;> simp [taskCore, h, leaseCore] at ih ⊢ <;> exact ih

theorem issuesN_eq_nil {v : alloc.vec.Vec issue_number.IssueNumber} : issuesN v = [] ↔ v.val = [] := by
  simp [issuesN]

theorem wellFormed_iff_core (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) :
    WellFormed p e ↔ WFCore (tasksCore p) (slotsCore p) p.max_workers.val e.val := by
  simp only [tasksCore, slotsCore]
  constructor
  · intro h
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
    · simpa [List.map_map, Function.comp_def, taskCore] using h.task_keys_nodup
    · simpa [List.map_map, Function.comp_def, slotCore] using h.worker_keys_nodup
    · simpa using h.slots_le_cap
    · simpa [taskCore] using h.assigned_iff_lease
    · simp only [List.forall_mem_map, taskCore, Option.map_eq_some_iff, forall_exists_index, and_imp]
      rintro t ht _ l hl rfl
      obtain ⟨hk, s, hs, hw, hle, hc⟩ := h.lease_to_slot t ht l hl
      exact ⟨hk, slotCore s, List.mem_map_of_mem hs, hw, hle, hc⟩
    · simp only [List.forall_mem_map, slotCore]
      intro s hs k hk
      obtain ⟨hle, t, ht, htk, l, hl, hw⟩ := h.slot_to_lease s hs k hk
      exact ⟨hle, taskCore t, List.mem_map_of_mem ht, htk, leaseCore l, by simp [taskCore, hl], hw⟩
    · simpa [slotCore] using h.leased_has_task
    · simp only [List.forall_mem_map, taskCore, Option.map_eq_some_iff, forall_exists_index, and_imp]
      rintro t ht _ l hl rfl
      exact h.epochs_lt_next t ht l hl
    · rw [epochs_core]; exact h.epochs_nodup
    · simpa [taskCore] using h.linked_sorted
    · simpa [taskCore] using h.blocked_sorted
    · simpa [taskCore] using h.blocked_disj_linked
    · simp only [List.forall_mem_map, taskCore, issuesN_eq_nil]
      exact h.assigned_unblocked
    · simpa [List.pairwise_map, taskCore] using h.issue_disjoint
    · simpa [List.pairwise_map, taskCore] using h.pr_unique
  · intro h
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
    · simpa [List.map_map, Function.comp_def, taskCore] using h.task_keys_nodup
    · simpa [List.map_map, Function.comp_def, slotCore] using h.worker_keys_nodup
    · simpa using h.slots_le_cap
    · simpa [taskCore] using h.assigned_iff_lease
    · intro t ht l hl
      obtain ⟨hk, s, hs, hw, hle, hc⟩ :=
        h.lease_to_slot (taskCore t) (List.mem_map_of_mem ht) (leaseCore l) (by simp [taskCore, hl])
      obtain ⟨s0, hs0, rfl⟩ := List.mem_map.mp hs
      exact ⟨hk, s0, hs0, hw, hle, hc⟩
    · intro s hs k hk
      obtain ⟨hle, t, ht, htk, l, hl, hw⟩ := h.slot_to_lease (slotCore s) (List.mem_map_of_mem hs) k hk
      obtain ⟨t0, ht0, rfl⟩ := List.mem_map.mp ht
      simp only [taskCore, Option.map_eq_some_iff] at hl
      obtain ⟨l0, hl0, rfl⟩ := hl
      exact ⟨hle, t0, ht0, htk, l0, hl0, hw⟩
    · simpa [slotCore] using h.leased_has_task
    · intro t ht l hl
      exact h.epochs_lt_next (taskCore t) (List.mem_map_of_mem ht) (leaseCore l) (by simp [taskCore, hl])
    · rw [← epochs_core]; exact h.epochs_nodup
    · simpa [taskCore] using h.linked_sorted
    · simpa [taskCore] using h.blocked_sorted
    · simpa [taskCore] using h.blocked_disj_linked
    · intro t ht ha
      exact issuesN_eq_nil.mp (h.assigned_unblocked (taskCore t) (List.mem_map_of_mem ht) ha)
    · simpa [List.pairwise_map, taskCore] using h.issue_disjoint
    · simpa [List.pairwise_map, taskCore] using h.pr_unique

/-- 核が等しく `max_workers` が等しければ、`WellFormed` は移る。 -/
theorem wellFormed_congr {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (ht : tasksCore p' = tasksCore p) (hs : slotsCore p' = slotsCore p) (hm : p'.max_workers = p.max_workers)
    (h : WellFormed p e) : WellFormed p' e := by
  rw [wellFormed_iff_core] at h ⊢
  rw [ht, hs, hm]
  exact h

end WorkstealDomainProofs

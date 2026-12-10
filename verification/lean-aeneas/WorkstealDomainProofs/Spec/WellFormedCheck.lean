import WorkstealDomainProofs.Spec.Total
import WorkstealDomainProofs.Spec.Queries

/-! 実行時判定 `is_well_formed` の仕様：失敗せず（`is_well_formed_nofail`）、`true` を返したならば `WellFormed` で
ある（`is_well_formed_sound`）。

`is_well_formed` は `WellFormed` の 15 フィールドを、タスク単体（`all_tasks_ok`）・タスクの組（`all_task_pairs_ok`）・
スロット単体とスロットの組（`all_slots_ok`）の 3 つのループで判定する。健全性は各ループの「`ok true` で返ったならば」の
部分正当性（`*_ok`）を組み合わせて示し、失敗しないことはループごとに別に示す（`*_nofail`）。完全性
（`WellFormed` ならば `true`）は示さず、Rust の回帰試験で `assert_well_formed` との一致を確かめている。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-! ### 部品 -/

theorem is_leased_state_eq (s : worker_slot_state.WorkerSlotState) :
    well_formedness.is_leased_state s = ok (isLeased s) := by
  unfold well_formedness.is_leased_state
  cases s <;> simp [isLeased]

theorem sortedNodup_of_length_le_one {l : List Nat} (h : l.length ≤ 1) : SortedNodup l := by
  match l, h with
  | [], _ => exact List.Pairwise.nil
  | [_], _ => exact List.pairwise_singleton _ _

theorem sortedNodup_cons_cons {a b : Nat} {l : List Nat} (hab : a < b) (h : SortedNodup (b :: l)) :
    SortedNodup (a :: b :: l) := by
  unfold SortedNodup at *
  rw [List.pairwise_cons]
  refine ⟨?_, h⟩
  intro x hx
  rcases List.mem_cons.mp hx with rfl | hx
  · exact hab
  · exact Nat.lt_trans hab ((List.pairwise_cons.mp h).1 x hx)

/-! ### 健全性（部分正当性） -/

theorem is_strictly_ascending_loop_ok (s : Slice issue_number.IssueNumber) (i : Usize) (h1 : 1 ≤ i.val)
    (hx : well_formedness.is_strictly_ascending_loop s i = ok true) :
    SortedNodup (nv (s.val.drop (i.val - 1))) := by
  unfold well_formedness.is_strictly_ascending_loop at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    have hlt' : i.val < s.val.length := by scalar_tac
    pstep hx as i2 hi2
    have hi2' := usize_sub_one_eq_ok hi2
    rw [bind_tc_eq_ok] at hx
    obtain ⟨x, hxi, hx⟩ := hx
    obtain ⟨hxl, rfl⟩ := slice_index_eq_ok hxi
    pstep hx as v1 hv1
    rw [bind_tc_eq_ok] at hx
    obtain ⟨y, hyi, hx⟩ := hx
    obtain ⟨hyl, rfl⟩ := slice_index_eq_ok hyi
    pstep hx as v2 hv2
    have e1 := issue_get_eq hv1
    have e2 := issue_get_eq hv2
    subst e1 e2
    split at hx
    · simp at hx
    · rename_i hge
      pstep hx as i5 hi5
      have hi5' := usize_add_one_eq_ok hi5
      have ih := is_strictly_ascending_loop_ok s i5 (by omega) hx
      have hlt2 : s.val[i2.val].val < s.val[i.val].val := by scalar_tac
      have hd1 : i.val - 1 = i2.val := by omega
      have hd2 : i5.val - 1 = i.val := by omega
      have hd3 : i2.val + 1 = i.val := by omega
      rw [hd2, drop_cons_nv hlt'] at ih
      rw [hd1, drop_cons_nv hxl, hd3, drop_cons_nv hlt']
      exact sortedNodup_cons_cons hlt2 ih
  · rename_i hge
    apply sortedNodup_of_length_le_one
    have : s.val.length ≤ i.val := by scalar_tac
    simp only [nv, List.length_map, List.length_drop]
    omega
termination_by s.val.length - i.val
decreasing_by scalar_tac

theorem lease_matches_state_ok (t : task.Task) (hx : well_formedness.lease_matches_state t = ok true) :
    (t.state = .Assigned ↔ t.active_lease.isSome) ∧ (t.state = .Assigned → t.blocked_by_issues.val = []) := by
  unfold well_formedness.lease_matches_state at hx
  simp only [taskState_eq_eq, bind_ok, alloc.vec.Vec.is_empty, core.option.Option.is_some] at hx
  by_cases hs : t.state = .Assigned <;> cases hl : t.active_lease <;>
    simp_all [alloc.vec.Vec.length, List.length_eq_zero_iff]

/-- タスク単体の判定（`Assigned` とリース、Issue 列の整列と自己依存）。 -/
def TaskShape (t : task.Task) : Prop :=
  ((t.state = .Assigned ↔ t.active_lease.isSome) ∧ (t.state = .Assigned → t.blocked_by_issues.val = [])) ∧
    SortedNodup (issuesN t.linked_issues) ∧ SortedNodup (issuesN t.blocked_by_issues) ∧
    (issuesN t.blocked_by_issues).Disjoint (issuesN t.linked_issues)

theorem task_shape_ok_ok (t : task.Task) (hx : well_formedness.task_shape_ok t = ok true) : TaskShape t := by
  unfold well_formedness.task_shape_ok at hx
  pstep hx as b hb
  split at hx
  · rename_i hbt
    subst hbt
    pstep hx as b1 hb1
    split at hx
    · rename_i hb1t
      subst hb1t
      pstep hx as b2 hb2
      split at hx
      · rename_i hb2t
        subst hb2t
        pstep hx as b3 hb3
        have hl := is_strictly_ascending_loop_ok _ 1#usize (by simp) hb1
        have hbl := is_strictly_ascending_loop_ok _ 1#usize (by simp) hb2
        have h10 : (1#usize).val - 1 = 0 := by simp
        rw [h10, List.drop_zero] at hl hbl
        simp only [vec_deref_val, nv_eq_issuesN] at hl hbl
        refine ⟨lease_matches_state_ok t hb, hl, hbl, ?_⟩
        have hdis := has_common_issue_loop_ok _ _ 0#usize 0#usize
          (by simpa [vec_deref_val, nv_eq_issuesN] using hbl) (by simpa [vec_deref_val, nv_eq_issuesN] using hl) hb3
          (by simpa using hx)
        simpa [vec_deref_val, nv_eq_issuesN] using hdis
      · simp at hx
    · simp at hx
  · simp at hx

theorem slot_holds_task_ok (s : worker_slot.WorkerSlot) (w : worker_key.WorkerKey) (k : task_key.TaskKey)
    (hx : well_formedness.slot_holds_task s w k = ok true) :
    s.worker_key = w ∧ isLeased s.state = true ∧ s.current_task = some k := by
  unfold well_formedness.slot_holds_task at hx
  simp only [workerKey_eq_eq, is_leased_state_eq, taskKey_eq_spec, bind_ok] at hx
  by_cases hw : s.worker_key = w <;> cases hl : isLeased s.state <;> cases hc : s.current_task <;> simp_all

/-- 稼働中のスロットが `w` のワーカーとして `k` のタスクを担当している。 -/
def SlotHolds (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (k : task_key.TaskKey) : Prop :=
  ∃ s ∈ p.slots.val, s.worker_key = w ∧ isLeased s.state = true ∧ s.current_task = some k

theorem has_slot_holding_task_loop_ok (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (k : task_key.TaskKey)
    (i : Usize) (hx : well_formedness.has_slot_holding_task_loop p w k i = ok true) : SlotHolds p w k := by
  unfold well_formedness.has_slot_holding_task_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    split at hx
    · rename_i hbt
      subst hbt
      exact ⟨_, List.getElem_mem hi, slot_holds_task_ok _ _ _ hb⟩
    · pstep hx as i2 hi2
      have := usize_add_one_eq_ok hi2
      exact has_slot_holding_task_loop_ok p w k i2 hx
  · simp at hx
termination_by p.slots.val.length - i.val
decreasing_by scalar_tac

/-- タスクのリースの判定（自身を指し、`next_epoch` より古く、担当スロットが稼働中）。 -/
def TaskLease (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) (t : task.Task) : Prop :=
  ∀ l, t.active_lease = some l → l.task_key = t.key ∧ l.epoch.val < e.val ∧ SlotHolds p l.worker_key t.key

theorem task_lease_ok_ok (p : repo_pool.RepoPool) (t : task.Task) (e : fencing_epoch.FencingEpoch)
    (hx : well_formedness.task_lease_ok p t e = ok true) : TaskLease p e t := by
  intro l hl
  unfold well_formedness.task_lease_ok at hx
  simp only [hl, taskKey_eq_spec, fencing_epoch.FencingEpoch.get, bind_ok] at hx
  split at hx
  · rename_i hk
    split at hx
    · rename_i hlt
      exact ⟨by simpa using hk, by scalar_tac, has_slot_holding_task_loop_ok _ _ _ _ hx⟩
    · simp at hx
  · simp at hx

theorem all_tasks_ok_loop_ok (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) (i : Usize)
    (hx : well_formedness.all_tasks_ok_loop p e i = ok true) :
    ∀ k (hk : k < p.tasks.val.length), i.val ≤ k → TaskShape p.tasks.val[k] ∧ TaskLease p e p.tasks.val[k] := by
  unfold well_formedness.all_tasks_ok_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    split at hx
    · rename_i hbt
      subst hbt
      pstep hx as b1 hb1
      split at hx
      · rename_i hb1t
        subst hb1t
        pstep hx as i2 hi2
        have hi2' := usize_add_one_eq_ok hi2
        have ih := all_tasks_ok_loop_ok p e i2 hx
        intro k hk hik
        by_cases hki : k = i.val
        · subst hki
          exact ⟨task_shape_ok_ok _ hb, task_lease_ok_ok _ _ _ hb1⟩
        · exact ih k hk (by omega)
      · simp at hx
    · simp at hx
  · intro k hk hik
    exfalso
    scalar_tac
termination_by p.tasks.val.length - i.val
decreasing_by scalar_tac

theorem same_lease_epoch_false (a b : task.Task) (hx : well_formedness.same_lease_epoch a b = ok false) :
    ∀ la lb, a.active_lease = some la → b.active_lease = some lb → la.epoch ≠ lb.epoch := by
  intro la lb ha hb
  unfold well_formedness.same_lease_epoch at hx
  simpa [ha, hb, fencing_epoch.FencingEpoch.get] using hx

/-- 異なる 2 タスクの両立条件（キー・リース世代の重複なし、アクティブ同士の Issue 排他と PR 一意）。 -/
def Compat (a b : task.Task) : Prop :=
  a.key ≠ b.key ∧ (∀ la lb, a.active_lease = some la → b.active_lease = some lb → la.epoch ≠ lb.epoch) ∧
    (isActive a.state = true → isActive b.state = true →
      (issuesN a.linked_issues).Disjoint (issuesN b.linked_issues) ∧
        ∀ n, a.pr_number = some n → b.pr_number ≠ some n)

theorem tasks_compatible_ok (a b : task.Task) (ha : SortedNodup (issuesN a.linked_issues))
    (hb : SortedNodup (issuesN b.linked_issues)) (hx : well_formedness.tasks_compatible a b = ok true) :
    Compat a b := by
  unfold well_formedness.tasks_compatible at hx
  pstep hx as b1 hb1
  rw [taskKey_eq_spec, ok_eq_ok_iff] at hb1
  subst hb1
  split at hx
  · simp at hx
  rename_i hk
  have hk' : a.key ≠ b.key := by simpa using hk
  pstep hx as b2 hb2
  split at hx
  · simp at hx
  rename_i hb2f
  have hep := same_lease_epoch_false a b (by simpa [hb2f] using hb2)
  pstep hx as b3 hb3
  have hb3' := spec_of_eq_ok (is_active_spec _) hb3
  split at hx
  · pstep hx as b4 hb4
    have hb4' := spec_of_eq_ok (is_active_spec _) hb4
    split at hx
    · pstep hx as b5 hb5
      split at hx
      · simp at hx
      · rename_i hb5f
        have hdis := has_common_issue_loop_ok _ _ 0#usize 0#usize
          (by simpa [vec_deref_val, nv_eq_issuesN] using ha) (by simpa [vec_deref_val, nv_eq_issuesN] using hb) hb5
          (by simpa using hb5f)
        refine ⟨hk', hep, fun _ _ => ⟨by simpa [vec_deref_val, nv_eq_issuesN] using hdis, ?_⟩⟩
        intro n hn
        rw [hn] at hx
        simp only at hx
        pstep hx as b6 hb6
        have hb6' := spec_of_eq_ok (option_pr_eq_spec _ _) hb6
        subst hb6'
        simpa using hx
    · rename_i hb4f
      refine ⟨hk', hep, fun _ h2 => ?_⟩
      rw [hb4'] at hb4f
      exact absurd h2 hb4f
  · rename_i hb3f
    refine ⟨hk', hep, fun h1 _ => ?_⟩
    rw [hb3'] at hb3f
    exact absurd h1 hb3f

theorem task_compatible_with_later_loop_ok (p : repo_pool.RepoPool) (i j : Usize)
    (hs : ∀ t ∈ p.tasks.val, SortedNodup (issuesN t.linked_issues))
    (hx : well_formedness.task_compatible_with_later_loop p i j = ok true) :
    ∀ m (hm : m < p.tasks.val.length) (hil : i.val < p.tasks.val.length), j.val ≤ m →
      Compat p.tasks.val[i.val] p.tasks.val[m] := by
  unfold well_formedness.task_compatible_with_later_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi0
    pidx hx as hj0
    pstep hx as b hb
    split at hx
    · rename_i hbt
      subst hbt
      pstep hx as j1 hj1
      have hj1' := usize_add_one_eq_ok hj1
      have ih := task_compatible_with_later_loop_ok p i j1 hs hx
      intro m hm hil hjm
      by_cases hmj : m = j.val
      · subst hmj
        exact tasks_compatible_ok _ _ (hs _ (List.getElem_mem _)) (hs _ (List.getElem_mem _)) hb
      · exact ih m hm hil (by omega)
    · simp at hx
  · intro m hm hil hjm
    exfalso
    scalar_tac
termination_by p.tasks.val.length - j.val
decreasing_by scalar_tac

theorem all_task_pairs_ok_loop_ok (p : repo_pool.RepoPool) (i : Usize)
    (hs : ∀ t ∈ p.tasks.val, SortedNodup (issuesN t.linked_issues))
    (hx : well_formedness.all_task_pairs_ok_loop p i = ok true) :
    ∀ a b (ha : a < p.tasks.val.length) (hb : b < p.tasks.val.length), i.val ≤ a → a < b →
      Compat p.tasks.val[a] p.tasks.val[b] := by
  unfold well_formedness.all_task_pairs_ok_loop at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    pstep hx as b0 hb0
    split at hx
    · rename_i hbt
      subst hbt
      pstep hx as i2 hi2
      have hi2' := usize_add_one_eq_ok hi2
      have ih := all_task_pairs_ok_loop_ok p i2 hs hx
      unfold well_formedness.task_compatible_with_later at hb0
      pstep hb0 as j hj
      have hj' := usize_add_one_eq_ok hj
      intro a b ha hb hia hab
      by_cases hai : a = i.val
      · subst hai
        exact task_compatible_with_later_loop_ok p i j hs hb0 b hb ha (by omega)
      · exact ih a b ha hb (by omega) hab
    · simp at hx
  · intro a b ha hb hia hab
    exfalso
    scalar_tac
termination_by p.tasks.val.length - i.val
decreasing_by scalar_tac

/-- `k` のタスクが `w` のワーカーへのリースを持つ。 -/
def TaskLeasedTo (p : repo_pool.RepoPool) (k : task_key.TaskKey) (w : worker_key.WorkerKey) : Prop :=
  ∃ t ∈ p.tasks.val, t.key = k ∧ ∃ l, t.active_lease = some l ∧ l.worker_key = w

theorem has_task_leased_to_loop_ok (p : repo_pool.RepoPool) (k : task_key.TaskKey) (w : worker_key.WorkerKey)
    (i : Usize) (hx : well_formedness.has_task_leased_to_loop p k w i = ok true) : TaskLeasedTo p k w := by
  unfold well_formedness.has_task_leased_to_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    rw [taskKey_eq_spec, ok_eq_ok_iff] at hb
    subst hb
    split at hx
    · rename_i hk
      split at hx
      · pstep hx as i2 hi2
        have := usize_add_one_eq_ok hi2
        exact has_task_leased_to_loop_ok p k w i2 hx
      · rename_i l hl
        pstep hx as b1 hb1
        rw [workerKey_eq_eq, ok_eq_ok_iff] at hb1
        subst hb1
        split at hx
        · rename_i hw
          exact ⟨_, List.getElem_mem hi, by simpa using hk, l, hl, by simpa using hw⟩
        · pstep hx as i2 hi2
          have := usize_add_one_eq_ok hi2
          exact has_task_leased_to_loop_ok p k w i2 hx
    · pstep hx as i2 hi2
      have := usize_add_one_eq_ok hi2
      exact has_task_leased_to_loop_ok p k w i2 hx
  · simp at hx
termination_by p.tasks.val.length - i.val
decreasing_by all_goals scalar_tac

/-- スロット単体の判定。 -/
def SlotShape (p : repo_pool.RepoPool) (s : worker_slot.WorkerSlot) : Prop :=
  (∀ k, s.current_task = some k → isLeased s.state = true ∧ TaskLeasedTo p k s.worker_key) ∧
    (isLeased s.state = true → s.current_task.isSome)

theorem slot_ok_ok (p : repo_pool.RepoPool) (s : worker_slot.WorkerSlot)
    (hx : well_formedness.slot_ok p s = ok true) : SlotShape p s := by
  unfold well_formedness.slot_ok at hx
  simp only [is_leased_state_eq, bind_ok] at hx
  refine ⟨fun k hk => ?_, fun hl => ?_⟩
  · rw [hk] at hx
    simp only at hx
    split at hx
    · rename_i hl
      exact ⟨hl, has_task_leased_to_loop_ok p k s.worker_key 0#usize hx⟩
    · simp at hx
  · cases hc : s.current_task with
    | none =>
      rw [hc] at hx
      simp [hl] at hx
    | some k => simp

theorem worker_key_unique_after_loop_ok (p : repo_pool.RepoPool) (i j : Usize)
    (hx : well_formedness.worker_key_unique_after_loop p i j = ok true) :
    ∀ m (hm : m < p.slots.val.length) (hil : i.val < p.slots.val.length), j.val ≤ m →
      p.slots.val[i.val].worker_key ≠ p.slots.val[m].worker_key := by
  unfold well_formedness.worker_key_unique_after_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi0
    pidx hx as hj0
    pstep hx as b hb
    rw [workerKey_eq_eq, ok_eq_ok_iff] at hb
    subst hb
    split at hx
    · simp at hx
    · rename_i hne
      pstep hx as j1 hj1
      have hj1' := usize_add_one_eq_ok hj1
      have ih := worker_key_unique_after_loop_ok p i j1 hx
      intro m hm hil hjm
      by_cases hmj : m = j.val
      · subst hmj
        simpa using hne
      · exact ih m hm hil (by omega)
  · intro m hm hil hjm
    exfalso
    scalar_tac
termination_by p.slots.val.length - j.val
decreasing_by scalar_tac

theorem all_slots_ok_loop_ok (p : repo_pool.RepoPool) (i : Usize)
    (hx : well_formedness.all_slots_ok_loop p i = ok true) :
    ∀ k (hk : k < p.slots.val.length), i.val ≤ k → SlotShape p p.slots.val[k] ∧
      ∀ m (hm : m < p.slots.val.length), k < m → p.slots.val[k].worker_key ≠ p.slots.val[m].worker_key := by
  unfold well_formedness.all_slots_ok_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    split at hx
    · rename_i hbt
      subst hbt
      pstep hx as b1 hb1
      split at hx
      · rename_i hb1t
        subst hb1t
        pstep hx as i2 hi2
        have hi2' := usize_add_one_eq_ok hi2
        have ih := all_slots_ok_loop_ok p i2 hx
        unfold well_formedness.worker_key_unique_after at hb1
        pstep hb1 as j hj
        have hj' := usize_add_one_eq_ok hj
        intro k hk hik
        by_cases hki : k = i.val
        · subst hki
          exact ⟨slot_ok_ok _ _ hb, fun m hm hkm => worker_key_unique_after_loop_ok p i j hb1 m hm hk (by omega)⟩
        · exact ih k hk (by omega)
      · simp at hx
    · simp at hx
  · intro k hk hik
    exfalso
    scalar_tac
termination_by p.slots.val.length - i.val
decreasing_by scalar_tac

/-- 健全性：`is_well_formed` が `true` を返したならば、プールは `WellFormed` である。 -/
theorem is_well_formed_sound {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (hx : well_formedness.is_well_formed p e = ok true) : WellFormed p e := by
  unfold well_formedness.is_well_formed at hx
  pstep hx as cap hcap
  have hcap' : cap.val = p.max_workers.val := by
    unfold max_workers.MaxWorkers.as_usize at hcap
    simp only [ok_eq_ok_iff] at hcap
    subst hcap
    simp
  split at hx
  swap
  · simp at hx
  rename_i hle
  pstep hx as b1 hb1
  split at hx
  swap
  · simp at hx
  rename_i hb1t
  subst hb1t
  pstep hx as b2 hb2
  split at hx
  swap
  · simp at hx
  rename_i hb2t
  subst hb2t
  have hT := all_tasks_ok_loop_ok p e 0#usize hb1
  have hT' : ∀ t ∈ p.tasks.val, TaskShape t ∧ TaskLease p e t := by
    intro t ht
    obtain ⟨k, hk, rfl⟩ := List.mem_iff_getElem.mp ht
    exact hT k hk (by simp)
  have hsorted : ∀ t ∈ p.tasks.val, SortedNodup (issuesN t.linked_issues) := fun t ht => (hT' t ht).1.2.1
  have hP := all_task_pairs_ok_loop_ok p 0#usize hsorted hb2
  have hPair : p.tasks.val.Pairwise Compat :=
    List.pairwise_iff_getElem.mpr (fun a b ha hb hab => hP a b ha hb (by simp) hab)
  have hS := all_slots_ok_loop_ok p 0#usize hx
  have hS' : ∀ s ∈ p.slots.val, SlotShape p s := by
    intro s hs
    obtain ⟨k, hk, rfl⟩ := List.mem_iff_getElem.mp hs
    exact (hS k hk (by simp)).1
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [List.Nodup, List.pairwise_map]
    exact hPair.imp (fun h => h.1)
  · rw [List.Nodup, List.pairwise_map]
    exact List.pairwise_iff_getElem.mpr (fun a b ha hb hab => (hS a ha (by simp)).2 b hb hab)
  · scalar_tac
  · exact fun t ht => (hT' t ht).1.1.1
  · intro t ht l hl
    obtain ⟨h1, -, s, hs, hw, hle, hc⟩ := (hT' t ht).2 l hl
    exact ⟨h1, s, hs, hw, hle, hc⟩
  · exact fun s hs k hk => (hS' s hs).1 k hk
  · exact fun s hs hl => (hS' s hs).2 hl
  · exact fun t ht l hl => ((hT' t ht).2 l hl).2.1
  · rw [List.Nodup, List.pairwise_map, List.pairwise_filterMap]
    exact hPair.imp (fun h la hla lb hlb => h.2.1 la lb (Option.mem_def.mp hla) (Option.mem_def.mp hlb))
  · exact fun t ht => (hT' t ht).1.2.1
  · exact fun t ht => (hT' t ht).1.2.2.1
  · exact fun t ht => (hT' t ht).1.2.2.2
  · exact fun t ht => (hT' t ht).1.1.2
  · exact hPair.imp (fun h ha hb => (h.2.2 ha hb).1)
  · exact hPair.imp (fun h ha hb => (h.2.2 ha hb).2)

/-! ### 失敗しないこと -/

theorem is_strictly_ascending_loop_nofail (s : Slice issue_number.IssueNumber) (i : Usize) (h1 : 1 ≤ i.val) :
    well_formedness.is_strictly_ascending_loop s i ⦃ _ => True ⦄ := by
  unfold well_formedness.is_strictly_ascending_loop
  simp only [issue_number.IssueNumber.get, bind_ok]
  by_cases hlt : i.val < s.val.length
  · have hc : i < Slice.len s := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨i2, hi2⟩
    step as ⟨x, hx⟩
    step as ⟨y, hy⟩
    split
    · simp
    · step as ⟨i5, hi5⟩
      exact is_strictly_ascending_loop_nofail s i5 (by scalar_tac)
  · have hc : ¬ i < Slice.len s := by scalar_tac
    simp [hc]
termination_by s.val.length - i.val
decreasing_by scalar_decr_tac

theorem task_shape_ok_nofail (t : task.Task) : well_formedness.task_shape_ok t ⦃ _ => True ⦄ := by
  unfold well_formedness.task_shape_ok well_formedness.lease_matches_state well_formedness.is_strictly_ascending
    issue_set.has_common_issue
  simp only [taskState_eq_eq, bind_ok, alloc.vec.Vec.is_empty]
  repeat' (first
    | (refine WP.spec_bind (is_strictly_ascending_loop_nofail _ 1#usize (by simp)) (fun _ _ => ?_))
    | (refine WP.spec_bind (has_common_issue_loop_nofail _ _ _ _) (fun _ _ => ?_))
    | split
    | simp)

theorem has_slot_holding_task_loop_nofail (p : repo_pool.RepoPool) (w : worker_key.WorkerKey)
    (k : task_key.TaskKey) (i : Usize) : well_formedness.has_slot_holding_task_loop p w k i ⦃ _ => True ⦄ := by
  unfold well_formedness.has_slot_holding_task_loop
  by_cases hlt : i.val < p.slots.val.length
  · have hc : i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨s, hs⟩
    have next : (do
        let s1 ← i + 1#usize
        well_formedness.has_slot_holding_task_loop p w k s1) ⦃ _ => True ⦄ := by
      step as ⟨i2, hi2⟩
      exact has_slot_holding_task_loop_nofail p w k i2
    refine WP.spec_bind (m := well_formedness.slot_holds_task s w k) (Pₘ := fun _ => True) ?_ (fun b _ => ?_)
    · unfold well_formedness.slot_holds_task
      simp only [workerKey_eq_eq, is_leased_state_eq, taskKey_eq_spec, bind_ok]
      repeat' (first | split | simp)
    · split
      · simp
      · exact next
  · have hc : ¬ i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp [hc]
termination_by p.slots.val.length - i.val
decreasing_by scalar_decr_tac

theorem task_lease_ok_nofail (p : repo_pool.RepoPool) (t : task.Task) (e : fencing_epoch.FencingEpoch) :
    well_formedness.task_lease_ok p t e ⦃ _ => True ⦄ := by
  unfold well_formedness.task_lease_ok
  simp only [taskKey_eq_spec, fencing_epoch.FencingEpoch.get, bind_ok]
  repeat' (first
    | exact has_slot_holding_task_loop_nofail _ _ _ _
    | split
    | simp)

theorem all_tasks_ok_loop_nofail (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) (i : Usize) :
    well_formedness.all_tasks_ok_loop p e i ⦃ _ => True ⦄ := by
  unfold well_formedness.all_tasks_ok_loop
  by_cases hlt : i.val < p.tasks.val.length
  · have hc : i < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨t, ht⟩
    refine WP.spec_bind (task_shape_ok_nofail _) (fun b _ => ?_)
    split
    · refine WP.spec_bind (task_lease_ok_nofail _ _ _) (fun b1 _ => ?_)
      split
      · step as ⟨i2, hi2⟩
        exact all_tasks_ok_loop_nofail p e i2
      · simp
    · simp
  · have hc : ¬ i < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp [hc]
termination_by p.tasks.val.length - i.val
decreasing_by scalar_decr_tac

theorem same_lease_epoch_nofail (a b : task.Task) : well_formedness.same_lease_epoch a b ⦃ _ => True ⦄ := by
  unfold well_formedness.same_lease_epoch
  simp only [fencing_epoch.FencingEpoch.get, bind_ok]
  split
  · simp
  · split <;> simp

theorem tasks_compatible_nofail (a b : task.Task) : well_formedness.tasks_compatible a b ⦃ _ => True ⦄ := by
  unfold well_formedness.tasks_compatible issue_set.has_common_issue
  simp only [taskKey_eq_spec, bind_ok]
  split
  · simp
  · refine WP.spec_bind (same_lease_epoch_nofail a b) (fun _ _ => ?_)
    split
    · simp
    · refine WP.spec_bind (is_active_spec a) (fun _ _ => ?_)
      split
      · refine WP.spec_bind (is_active_spec b) (fun _ _ => ?_)
        split
        · refine WP.spec_bind (has_common_issue_loop_nofail _ _ _ _) (fun _ _ => ?_)
          split
          · simp
          · split
            · simp
            · refine WP.spec_bind (option_pr_eq_spec _ _) (fun _ _ => ?_)
              simp
        · simp
      · simp

theorem task_compatible_with_later_loop_nofail (p : repo_pool.RepoPool) (i j : Usize)
    (hi : i.val < p.tasks.val.length) :
    well_formedness.task_compatible_with_later_loop p i j ⦃ _ => True ⦄ := by
  unfold well_formedness.task_compatible_with_later_loop
  by_cases hlt : j.val < p.tasks.val.length
  · have hc : j < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨t, ht⟩
    step as ⟨t1, ht1⟩
    refine WP.spec_bind (tasks_compatible_nofail _ _) (fun b _ => ?_)
    split
    · step as ⟨j1, hj1⟩
      exact task_compatible_with_later_loop_nofail p i j1 hi
    · simp
  · have hc : ¬ j < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp [hc]
termination_by p.tasks.val.length - j.val
decreasing_by scalar_decr_tac

theorem all_task_pairs_ok_loop_nofail (p : repo_pool.RepoPool) (i : Usize) :
    well_formedness.all_task_pairs_ok_loop p i ⦃ _ => True ⦄ := by
  unfold well_formedness.all_task_pairs_ok_loop
  by_cases hlt : i.val < p.tasks.val.length
  · have hc : i < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    unfold well_formedness.task_compatible_with_later
    step as ⟨j, hj⟩
    refine WP.spec_bind (task_compatible_with_later_loop_nofail p i j hlt) (fun b _ => ?_)
    split
    · step as ⟨i2, hi2⟩
      exact all_task_pairs_ok_loop_nofail p i2
    · simp
  · have hc : ¬ i < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp [hc]
termination_by p.tasks.val.length - i.val
decreasing_by scalar_decr_tac

theorem has_task_leased_to_loop_nofail (p : repo_pool.RepoPool) (k : task_key.TaskKey) (w : worker_key.WorkerKey)
    (i : Usize) : well_formedness.has_task_leased_to_loop p k w i ⦃ _ => True ⦄ := by
  unfold well_formedness.has_task_leased_to_loop
  by_cases hlt : i.val < p.tasks.val.length
  · have hc : i < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨t, ht⟩
    simp only [taskKey_eq_spec, workerKey_eq_eq, bind_ok]
    have next : (do
        let t2 ← i + 1#usize
        well_formedness.has_task_leased_to_loop p k w t2) ⦃ _ => True ⦄ := by
      step as ⟨i2, hi2⟩
      exact has_task_leased_to_loop_nofail p k w i2
    repeat' (first
      | exact next
      | split
      | simp)
  · have hc : ¬ i < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp [hc]
termination_by p.tasks.val.length - i.val
decreasing_by scalar_decr_tac

theorem worker_key_unique_after_loop_nofail (p : repo_pool.RepoPool) (i j : Usize)
    (hi : i.val < p.slots.val.length) :
    well_formedness.worker_key_unique_after_loop p i j ⦃ _ => True ⦄ := by
  unfold well_formedness.worker_key_unique_after_loop
  by_cases hlt : j.val < p.slots.val.length
  · have hc : j < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨s, hs⟩
    step as ⟨s1, hs1⟩
    simp only [workerKey_eq_eq, bind_ok]
    split
    · simp
    · step as ⟨j1, hj1⟩
      exact worker_key_unique_after_loop_nofail p i j1 hi
  · have hc : ¬ j < alloc.vec.Vec.len p.slots := by scalar_tac
    simp [hc]
termination_by p.slots.val.length - j.val
decreasing_by scalar_decr_tac

theorem all_slots_ok_loop_nofail (p : repo_pool.RepoPool) (i : Usize) :
    well_formedness.all_slots_ok_loop p i ⦃ _ => True ⦄ := by
  unfold well_formedness.all_slots_ok_loop
  by_cases hlt : i.val < p.slots.val.length
  · have hc : i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨s, hs⟩
    refine WP.spec_bind (m := well_formedness.slot_ok p s) (Pₘ := fun _ => True) ?_ (fun b _ => ?_)
    · unfold well_formedness.slot_ok
      simp only [is_leased_state_eq, bind_ok]
      split
      · simp
      · split
        · exact has_task_leased_to_loop_nofail _ _ _ _
        · simp
    · split
      · unfold well_formedness.worker_key_unique_after
        step as ⟨j, hj⟩
        refine WP.spec_bind (worker_key_unique_after_loop_nofail p i j hlt) (fun b1 _ => ?_)
        split
        · step as ⟨i2, hi2⟩
          exact all_slots_ok_loop_nofail p i2
        · simp
      · simp
  · have hc : ¬ i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp [hc]
termination_by p.slots.val.length - i.val
decreasing_by scalar_decr_tac

/-- 失敗しないこと：`is_well_formed` は必ず値を返す。 -/
theorem is_well_formed_nofail (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) :
    well_formedness.is_well_formed p e ⦃ _ => True ⦄ := by
  unfold well_formedness.is_well_formed max_workers.MaxWorkers.as_usize
  simp only [bind_ok]
  split
  · refine WP.spec_bind (all_tasks_ok_loop_nofail p e 0#usize) (fun b _ => ?_)
    split
    · refine WP.spec_bind (all_task_pairs_ok_loop_nofail p 0#usize) (fun b1 _ => ?_)
      split
      · exact all_slots_ok_loop_nofail p 0#usize
      · simp
    · simp
  · simp

/-- 全正当性の形：`is_well_formed` は必ず値を返し、`true` ならば `WellFormed` である。 -/
theorem is_well_formed_spec (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) :
    well_formedness.is_well_formed p e ⦃ b => b = true → WellFormed p e ⦄ :=
  spec_of_nofail_ok (is_well_formed_nofail p e) (fun _ hb hbt => is_well_formed_sound (hbt ▸ hb))

end WorkstealDomainProofs

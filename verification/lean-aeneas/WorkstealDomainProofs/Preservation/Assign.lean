import WorkstealDomainProofs.Preservation.Release
import WorkstealDomainProofs.FencingEpoch

/-! 割当（`schedule_next` / `steal_task`）の保存。

候補選択のループは健全性だけを示す（返す位置が境界内で、そのタスクが `Queued` かつ未解決依存なし）。
割当本体 `assign_task_to_slot` は核の上の `wfcore_assign` で閉じる。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 返された位置のタスクが割当可能（`Queued` かつ未解決依存なし）。 -/
def SchedOk (p : repo_pool.RepoPool) (o : Option Usize) : Prop :=
  ∀ j, o = some j → ∃ hj : j.val < p.tasks.val.length,
    p.tasks.val[j.val].state = .Queued ∧ p.tasks.val[j.val].blocked_by_issues.val = []

theorem schedOk_none (p : repo_pool.RepoPool) : SchedOk p none := fun _ h => by simp at h

theorem is_schedulable_true {t : task.Task} (hx : task.Task.is_schedulable t = ok true) :
    t.state = .Queued ∧ t.blocked_by_issues.val = [] := by
  unfold task.Task.is_schedulable at hx
  pstep hx as b hb
  rw [taskState_eq_eq, ok_eq_ok_iff] at hb
  subst hb
  split at hx
  · rename_i hq
    pstep hx as b1 hb1
    split at hx
    · simp at hx
    · simp only [alloc.vec.Vec.is_empty, ok_eq_ok_iff, decide_eq_true_eq] at hx
      exact ⟨by simpa using hq, List.eq_nil_of_length_eq_zero hx⟩
  · simp at hx

theorem schedOk_some {p : repo_pool.RepoPool} {j : Usize} (hj : j.val < p.tasks.val.length)
    (hb : task.Task.is_schedulable p.tasks.val[j.val] = ok true) : SchedOk p (some j) := by
  intro k hk
  simp only [Option.some.injEq] at hk
  subst hk
  exact ⟨hj, is_schedulable_true hb⟩

theorem pick_from_local_deque_loop_ok (p : repo_pool.RepoPool) (si i : Usize) {o}
    (hx : scheduling.pick_from_local_deque_loop p si i = ok o) : SchedOk p o := by
  unfold scheduling.pick_from_local_deque_loop at hx
  pidx hx as hs
  split at hx
  · pidx hx as hk
    pstep hx as o1 ho1
    cases o1 with
    | none =>
      simp only at hx
      pstep hx as i2 hi2
      have hi2' := uadd_eq_ok hi2
      exact pick_from_local_deque_loop_ok p si i2 hx
    | some ti =>
      simp only at hx
      pidx hx as hti
      pstep hx as b hb
      split at hx
      · simp only [ok_eq_ok_iff] at hx; subst hx; subst b; exact schedOk_some hti hb
      · pstep hx as i2 hi2
        have hi2' := uadd_eq_ok hi2
        exact pick_from_local_deque_loop_ok p si i2 hx
  · simp only [ok_eq_ok_iff] at hx; subst hx; exact schedOk_none p
termination_by ((p.slots.val[si.val]?).map (fun ws => ws.local_deque.entries.val.length)).getD 0 - i.val
decreasing_by all_goals (simp [List.getElem?_eq_getElem hs]; scalar_tac)

theorem pick_merge_queue_recovery_loop_ok (p : repo_pool.RepoPool) (i : Usize) {o}
    (hx : scheduling.pick_merge_queue_recovery_from_global_loop p i = ok o) : SchedOk p o := by
  unfold scheduling.pick_merge_queue_recovery_from_global_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hk
    pstep hx as o1 ho1
    cases o1 with
    | none =>
      simp only at hx
      pstep hx as i2 hi2
      have hi2' := uadd_eq_ok hi2
      exact pick_merge_queue_recovery_loop_ok p i2 hx
    | some ti =>
      simp only at hx
      pidx hx as hti
      pstep hx as b hb
      split at hx
      · subst b
        pstep hx as pt hpt
        pstep hx as b1 hb1
        split at hx
        · simp only [ok_eq_ok_iff] at hx; subst hx; exact schedOk_some hti hb
        · pstep hx as i2 hi2
          have hi2' := uadd_eq_ok hi2
          exact pick_merge_queue_recovery_loop_ok p i2 hx
      · pstep hx as i2 hi2
        have hi2' := uadd_eq_ok hi2
        exact pick_merge_queue_recovery_loop_ok p i2 hx
  · simp only [ok_eq_ok_iff] at hx; subst hx; exact schedOk_none p
termination_by p.global_queue.entries.val.length - i.val
decreasing_by all_goals scalar_tac

theorem pick_best_from_global_loop_ok (p : repo_pool.RepoPool) (best : Option Usize) (rank : U8) (i : Usize)
    (hb0 : SchedOk p best) {o} (hx : scheduling.pick_best_from_global_loop p best rank i = ok o) : SchedOk p o := by
  unfold scheduling.pick_best_from_global_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hk
    pstep hx as o1 ho1
    pstep hx as ⟨best1, rank1⟩ hbr
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have hb1 : SchedOk p best1 := by
      cases o1 with
      | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hbr; rw [← hbr.1]; exact hb0
      | some ti =>
        simp only at hbr
        pidx hbr as hti
        pstep hbr as b hb
        split at hbr
        · subst b
          pstep hbr as pt hpt
          pstep hbr as rk hrk
          split at hbr
          · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hbr; rw [← hbr.1]; exact schedOk_some hti hb
          · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hbr; rw [← hbr.1]; exact hb0
        · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hbr; rw [← hbr.1]; exact hb0
    exact pick_best_from_global_loop_ok p best1 rank1 i2 hb1 hx
  · simp only [ok_eq_ok_iff] at hx; subst hx; exact hb0
termination_by p.global_queue.entries.val.length - i.val
decreasing_by scalar_tac

theorem steal_task_loop_ok (p : repo_pool.RepoPool) (thief vi : Usize) {o}
    (hx : scheduling.steal_task_loop p.repo_key p.max_workers p.slots p.global_queue p.tasks p.paused thief vi = ok o) :
    SchedOk p o := by
  unfold scheduling.steal_task_loop at hx
  dsimp only at hx
  split at hx
  · split at hx
    · pstep hx as o1 ho1
      have hs := pick_from_local_deque_loop_ok _ _ _ ho1
      cases o1 with
      | none =>
        simp only at hx
        pstep hx as i2 hi2
        have hi2' := uadd_eq_ok hi2
        exact steal_task_loop_ok p thief i2 hx
      | some ti =>
        simp only [ok_eq_ok_iff] at hx; subst hx; exact hs
    · pstep hx as i2 hi2
      have hi2' := uadd_eq_ok hi2
      exact steal_task_loop_ok p thief i2 hx
  · simp only [ok_eq_ok_iff] at hx; subst hx; exact schedOk_none p
termination_by p.slots.val.length - vi.val
decreasing_by all_goals scalar_tac

/-- deque からの除去ループはスロットの核を変えない。 -/
theorem assign_task_to_slot_loop_core (v : alloc.vec.Vec worker_slot.WorkerSlot) (k : task_key.TaskKey) (s : Usize)
    {v'} (hx : scheduling.assign_task_to_slot_loop v k s = ok v') :
    v'.val.map slotCore = v.val.map slotCore := by
  unfold scheduling.assign_task_to_slot_loop at hx
  dsimp only at hx
  split at hx
  · pmut hx
    pstep hx as ld hld
    pstep hx as s1 hs1
    have hs1' := uadd_eq_ok hs1
    rw [assign_task_to_slot_loop_core _ k s1 hx, alloc.vec.Vec.set_val_eq]
    exact map_set_of_eq _ _ _ _ (fun _ => rfl)
  · simp only [ok_eq_ok_iff] at hx; subst hx; rfl
termination_by v.val.length - s.val
decreasing_by simp_all [alloc.vec.Vec.set_val_eq]; scalar_tac

/-- 割当本体：非稼働スロットと割当可能なタスクに対し、epoch `ep` のリースを張って次の epoch を進める。 -/
theorem wf_assign_task_to_slot {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {si ti : Usize}
    {now r} (h : WellFormed p e) (hsi : si.val < p.slots.val.length)
    (hidle : p.slots.val[si.val].state = .Idle) (hs : SchedOk p (some ti))
    (hx : scheduling.assign_task_to_slot p si ti e now = ok (r, p', e')) : WellFormed p' e' := by
  obtain ⟨hti, hq, hblk⟩ := hs ti rfl
  have hnl : p.tasks.val[ti.val].active_lease = none := by
    cases hl : p.tasks.val[ti.val].active_lease with
    | none => rfl
    | some l =>
      have := (h.assigned_iff_lease _ (List.getElem_mem hti)).mpr (by simp [hl])
      rw [hq] at this; exact absurd this (by decide)
  unfold scheduling.assign_task_to_slot at hx
  pstep hx as rr hrr
  pstep hx as cf hcf
  cases cf with
  | Break res =>
    simp only at hx
    pfinish hx
    obtain ⟨-, rfl, rfl⟩ := hx
    exact h
  | Continue val =>
    simp only at hx
    have hnext : e.val < val.val := by
      rcases FencingEpoch.fencing_epoch_checked_next_monotonic e with ⟨n, hn, hlt⟩ | hn
      · rw [hn, ok_eq_ok_iff] at hrr
        subst hrr
        simp [core.result.Result.Insts.CoreOpsTry.branch] at hcf
        subst hcf
        exact hlt
      · rw [hn, ok_eq_ok_iff] at hrr
        subst hrr
        simp [core.result.Result.Insts.CoreOpsTry.branch] at hcf
    pidx hx as hsi0
    pidx hx as hti0
    pstep hx as a ha
    pstep hx as rs hrs
    pstep hx as gpq hgpq
    pstep hx as v hv
    have hvc := assign_task_to_slot_loop_core _ _ _ hv
    have hvlen : v.val.length = p.slots.val.length := by
      have := congrArg List.length hvc; simpa using this
    pmut hx
    pstep hx as l hl
    unfold lease.Lease.new at hl
    simp only [ok_eq_ok_iff] at hl
    subst hl
    pmut hx; pmut hx; pmut hx
    pstep hx as o0 ho0
    pstep hx as o1 ho1
    pstep hx as o2 ho2
    split at hx <;>
    · pstep hx as o3 ho3
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, rfl⟩ := hx
      rw [wellFormed_iff_core] at h ⊢
      have hsl : (slotsCore p)[si.val]'(by simpa [slotsCore] using hsi) = slotCore p.slots.val[si.val] := by
        simp [slotsCore]
      have hw := wfcore_assign h (i := ti.val) (j := si.val) (by simpa [tasksCore] using hti)
        (by simpa [slotsCore] using hsi) (by simp [tasksCore, taskCore, hnl]) (by simp [tasksCore, taskCore, hblk, issuesN])
        (by simp [tasksCore, taskCore, hq, isActive]) (by rw [hsl]; simp [slotCore, hidle, isLeased]) hnext e rfl
      have := congrArg (fun l => l[si.val]?) hvc
      simp only [List.getElem?_map, List.getElem?_eq_getElem (show si.val < v.val.length by rw [hvlen]; exact hsi),
        List.getElem?_eq_getElem hsi, Option.map_some, Option.some.injEq] at this
      have hwk : (v.val[si.val]'(by rw [hvlen]; exact hsi)).worker_key = p.slots.val[si.val].worker_key := by
        simpa [slotCore] using congrArg SCore.wk this
      have hst : slotsCore { p with slots := v } = slotsCore p := by simp only [slotsCore]; exact hvc
      convert hw using 2
      · simp [tasksCore, alloc.vec.Vec.set_val_eq, List.map_set, taskCore, leaseCore, slotsCore, slotCore]
      · simp only [slotsCore, alloc.vec.Vec.set_val_eq, List.map_set] at hst ⊢
        rw [hst]
        simp [hwk, tasksCore, taskCore, slotCore, isLeased]

theorem slot_idle_of_ne_false {a : worker_slot_state.WorkerSlotState} {r : Bool}
    (h : core.cmp.PartialEq.ne.trait_default worker_slot_state.WorkerSlotState.Insts.CoreCmpPartialEqWorkerSlotState a
      .Idle = ok r) (hr : ¬ r = true) : a = .Idle := by
  rw [slotState_ne_eq, ok_eq_ok_iff] at h
  subst h
  simpa using hr

theorem wf_schedule_next {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (h : WellFormed p e) (hx : scheduling.schedule_next p w hb gp e now = ok (r, p', e')) : WellFormed p' e' := by
  unfold scheduling.schedule_next at hx
  split at hx
  · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  split at hx
  · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  pstep hx as b hb0
  split at hx
  swap
  · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  | some j =>
    simp only at hx
    pidx hx as hj
    pstep hx as b1 hb1
    split at hx
    · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
    rename_i hne
    have hidle := slot_idle_of_ne_false hb1 hne
    pstep hx as bc hbc
    pstep hx as cap hcap
    split at hx
    · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
    pstep hx as o1 ho1
    have hs1 := pick_merge_queue_recovery_loop_ok p 0#usize ho1
    pstep hx as cand hcand
    have hsc : SchedOk p cand := by
      cases o1 with
      | none =>
        simp only at hcand
        pstep hcand as o2 ho2
        have hs2 := pick_from_local_deque_loop_ok p j 0#usize ho2
        cases o2 with
        | none =>
          exact pick_best_from_global_loop_ok p none 255#u8 0#usize (schedOk_none p) hcand
        | some _ => simp only [ok_eq_ok_iff] at hcand; subst hcand; exact hs2
      | some _ => simp only [ok_eq_ok_iff] at hcand; subst hcand; exact hs1
    cases cand with
    | none => pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
    | some ti =>
      simp only at hx
      exact wf_assign_task_to_slot h hj hidle hsc hx

theorem wf_steal_task {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (h : WellFormed p e) (hx : scheduling.steal_task p w hb gp e now = ok (r, p', e')) : WellFormed p' e' := by
  unfold scheduling.steal_task at hx
  split at hx
  · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  split at hx
  · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  pstep hx as b hb0
  split at hx
  swap
  · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
  | some j =>
    simp only at hx
    pidx hx as hj
    pstep hx as b1 hb1
    split at hx
    · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
    rename_i hne
    have hidle := slot_idle_of_ne_false hb1 hne
    pstep hx as bc hbc
    pstep hx as cap hcap
    split at hx
    · pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
    pstep hx as st hst
    have hsc := steal_task_loop_ok p j 0#usize hst
    cases st with
    | none => pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact h
    | some ti =>
      simp only at hx
      exact wf_assign_task_to_slot h hj hidle hsc hx

end WorkstealDomainProofs

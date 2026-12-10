import WorkstealDomainProofs.Preservation.Reach

/-! スロットのワーカーキーの枠条件：`RepoPool::register_worker` 以外の公開 28 遷移は、プールのワーカーキーの列を
変えない（`apply_max_workers_reload` は順序を保つとは限らないが、再読込後に残るワーカーキーはすべて再読込前から
存在していたもの）。`SchedulerState` 層で、プール単位の歩みが新しい
`WorkerKey` を持ち込まないこと（`poolStep_noNewWorkers`）の根拠になる。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- スロット列のワーカーキー。 -/
def wkl (v : alloc.vec.Vec worker_slot.WorkerSlot) : List worker_key.WorkerKey := v.val.map (·.worker_key)

/-- プールのワーカーキーの列。 -/
def wks (p : repo_pool.RepoPool) : List worker_key.WorkerKey := wkl p.slots

theorem wkl_set (v : alloc.vec.Vec worker_slot.WorkerSlot) (j : Usize) (r : worker_slot.WorkerSlot)
    (h : ∀ hj : j.val < v.val.length, r.worker_key = v.val[j.val].worker_key) : wkl (v.set j r) = wkl v := by
  unfold wkl
  rw [alloc.vec.Vec.set_val_eq]
  exact map_set_of_eq _ _ _ _ h

theorem wkl_eq_core (v : alloc.vec.Vec worker_slot.WorkerSlot) : wkl v = (v.val.map slotCore).map SCore.wk := by
  simp [wkl, slotCore, Function.comp_def]

theorem wkl_of_core {v v' : alloc.vec.Vec worker_slot.WorkerSlot} (h : v'.val.map slotCore = v.val.map slotCore) :
    wkl v' = wkl v := by
  rw [wkl_eq_core, wkl_eq_core, h]

/-- プール単位の歩みの枠：ワーカーキーの列とリポジトリキーを変えない。 -/
abbrev KeyFrame (p p' : repo_pool.RepoPool) : Prop := wks p' = wks p ∧ p'.repo_key = p.repo_key

theorem KeyFrame.trans {p q r : repo_pool.RepoPool} (h1 : KeyFrame p q) (h2 : KeyFrame q r) : KeyFrame p r :=
  ⟨h2.1.trans h1.1, h2.2.trans h1.2⟩

theorem wks_of_coreEq {p p' : repo_pool.RepoPool} (h : CoreEq p p') : wks p' = wks p :=
  wkl_of_core (by simpa [slotsCore] using h.slots)

theorem wkl_of_core_set {v v' : alloc.vec.Vec worker_slot.WorkerSlot} {j : Nat} {x : SCore}
    (h : v'.val.map slotCore = (v.val.map slotCore).set j x)
    (hx : ∀ hj : j < v.val.length, x.wk = v.val[j].worker_key) : wkl v' = wkl v := by
  rw [wkl_eq_core, wkl_eq_core, h]
  exact map_set_of_eq _ _ _ _ (fun hj => by simp only [List.length_map] at hj; simp [hx hj, slotCore])

/-! ### 補助関数 -/

theorem remove_from_all_local_deques_loop_rk (p : repo_pool.RepoPool) (k : task_key.TaskKey) (i : Usize)
    {rk mw v gpq v1 b} (hx : pool_queries.remove_from_all_local_deques_loop p k i = ok (rk, mw, v, gpq, v1, b)) :
    rk = p.repo_key := by
  unfold pool_queries.remove_from_all_local_deques_loop at hx
  dsimp only at hx
  split at hx
  · pmut hx
    pstep hx as ld hld
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have := remove_from_all_local_deques_loop_rk _ k i2 hx
    exact this
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    exact hx.1.symm
termination_by p.slots.val.length - i.val
decreasing_by simp_all [alloc.vec.Vec.set_val_eq]; scalar_tac

theorem remove_from_all_local_deques_kf {p p' : repo_pool.RepoPool} {k}
    (hx : pool_queries.remove_from_all_local_deques p k = ok p') : KeyFrame p p' := by
  have hw := wks_of_coreEq (remove_from_all_local_deques_core p k hx)
  unfold pool_queries.remove_from_all_local_deques at hx
  pstep hx as ⟨rk, mw, v, gpq, v1, b⟩ hl
  simp only [ok_eq_ok_iff] at hx
  subst hx
  exact ⟨hw, remove_from_all_local_deques_loop_rk p k 0#usize hl⟩

theorem promote_local_recovery_to_global_kf {p p' : repo_pool.RepoPool} {i}
    (hx : pool_queries.promote_local_recovery_to_global p i = ok p') : KeyFrame p p' := by
  unfold pool_queries.promote_local_recovery_to_global at hx
  repeat' (first
    | (simp only [ok_eq_ok_iff] at hx; subst hx; exact ⟨rfl, rfl⟩)
    | (pstep hx as q hq; have hk := remove_from_all_local_deques_kf hq
       repeat' (first
         | (simp only [ok_eq_ok_iff] at hx; subst hx; exact hk)
         | (split at hx)
         | (pstep hx as x hx')))
    | (split at hx)
    | (pstep hx as x hx'))

theorem requeue_runnable_task_kf {p p' : repo_pool.RepoPool} {i}
    (hx : pool_queries.requeue_runnable_task p i = ok p') : KeyFrame p p' := by
  unfold pool_queries.requeue_runnable_task at hx
  pidx hx as hi
  pstep hx as pt hpt
  pstep hx as b hb
  split at hx
  · pstep hx as p1 hp1
    have hk := remove_from_all_local_deques_kf hp1
    pstep hx as g hg
    simp only [ok_eq_ok_iff] at hx; subst hx
    exact hk
  · pstep hx as b1 hb1
    split at hx
    · simp only [ok_eq_ok_iff] at hx; subst hx; exact ⟨rfl, rfl⟩
    · pstep hx as p1 hp1
      have hk := remove_from_all_local_deques_kf hp1
      pstep hx as g hg
      simp only [ok_eq_ok_iff] at hx; subst hx
      exact hk

theorem spill_kf {p p' : repo_pool.RepoPool} {j} (hx : pool_queries.spill_local_deque_to_global p j = ok p') :
    KeyFrame p p' := by
  obtain ⟨sl, gq, rfl, hsl⟩ := spill_local_deque_to_global_eq hx
  exact ⟨wkl_of_core hsl, rfl⟩

theorem release_worker_slot_kf {p p' : repo_pool.RepoPool} {w}
    (hx : pool_queries.release_worker_slot p w = ok p') : KeyFrame p p' := by
  unfold pool_queries.release_worker_slot at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff] at hx; subst hx; exact ⟨rfl, rfl⟩
  | some j =>
    simp only at hx
    pmut hx; pmut hx
    simp only [ok_eq_ok_iff] at hx
    subst hx
    exact ⟨wkl_set _ _ _ (fun _ => rfl), rfl⟩

theorem assign_task_to_slot_kf {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {si ti : Usize}
    {now r} (hx : scheduling.assign_task_to_slot p si ti e now = ok (r, p', e')) : KeyFrame p p' := by
  unfold scheduling.assign_task_to_slot at hx
  pstep hx as rr hrr
  pstep hx as cf hcf
  cases cf with
  | Break res =>
    simp only at hx
    pfinish hx
    obtain ⟨-, rfl, rfl⟩ := hx
    exact ⟨rfl, rfl⟩
  | Continue val =>
    simp only at hx
    pidx hx as hsi0
    pidx hx as hti0
    pstep hx as a ha
    pstep hx as rs hrs
    pstep hx as gpq hgpq
    pstep hx as v hv
    have hvc := assign_task_to_slot_loop_core _ _ _ hv
    pmut hx
    pstep hx as l hl
    pmut hx; pmut hx; pmut hx
    pstep hx as o0 ho0
    pstep hx as o1 ho1
    pstep hx as o2 ho2
    split at hx <;>
    · pstep hx as o3 ho3
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, rfl⟩ := hx
      exact ⟨(wkl_set _ _ _ (fun _ => rfl)).trans (wkl_of_core hvc), rfl⟩

theorem transition_task_to_merged_kf {p p1 : repo_pool.RepoPool} {idx : Usize} {closed now out out1}
    (hx : merge_queue.transition_task_to_merged p idx closed now out = ok (p1, out1)) : KeyFrame p p1 := by
  unfold merge_queue.transition_task_to_merged at hx
  pidx hx as hi0
  pstep hx as ⟨prev, b⟩ hb
  split at hx
  · pfinish hx; obtain ⟨rfl, -⟩ := hx; exact ⟨rfl, rfl⟩
  · pstep hx as pool1 hp1
    have hk1 : KeyFrame p pool1 := by
      split at hp1
      · simp only [ok_eq_ok_iff] at hp1; subst hp1; exact ⟨rfl, rfl⟩
      · pmut hp1
        have := release_worker_slot_kf hp1
        exact this
    pstep hx as gq hgq
    pstep hx as pool2 hp2
    have hk2 := remove_from_all_local_deques_kf hp2
    repeat' (first
      | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨rfl, -⟩ := hx; exact hk1.trans hk2)
      | (split at hx)
      | (pmut hx)
      | (pstep hx as x hx'))

theorem transition_task_to_merge_queue_kf {p p1 : repo_pool.RepoPool} {idx : Usize} {obs out b out1}
    (hx : merge_queue.transition_task_to_merge_queue p idx obs out = ok (b, p1, out1)) : KeyFrame p p1 := by
  unfold merge_queue.transition_task_to_merge_queue at hx
  pidx hx as hi0
  pstep hx as ⟨prev, b0⟩ hpb
  split at hx
  · pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact ⟨rfl, rfl⟩
  · pstep hx as pool1 hp1
    have hk1 : KeyFrame p pool1 := by
      split at hp1
      · simp only [ok_eq_ok_iff] at hp1; subst hp1; exact ⟨rfl, rfl⟩
      · pmut hp1
        pstep hp1 as o2 ho2
        cases o2 with
        | none => simp only [ok_eq_ok_iff] at hp1; subst hp1; exact ⟨rfl, rfl⟩
        | some j =>
          simp only at hp1
          pmut hp1; pmut hp1
          pstep hp1 as b1 hb1
          split at hp1
          · have h2 := spill_kf hp1
            exact ⟨h2.1.trans (wkl_set _ _ _ (fun _ => rfl)), h2.2⟩
          · simp only [ok_eq_ok_iff] at hp1; subst hp1
            exact ⟨wkl_set _ _ _ (fun _ => rfl), rfl⟩
    pstep hx as gq hgq
    pstep hx as pool2 hp2
    have hk2 := remove_from_all_local_deques_kf hp2
    pmut hx; pmut hx
    pfinish hx
    obtain ⟨-, rfl, -⟩ := hx
    exact hk1.trans hk2

/-- タスク・キュー・出力だけを変える遷移の型（スロットとリポジトリキーは変えない）。 -/
macro "kf_tasks_only " hx:ident : tactic =>
  `(tactic| repeat' (first
    | (simp only [WorkstealDomainProofs.ok_eq_ok_iff, Prod.mk.injEq] at $hx:ident; casesm* _ ∧ _; subst_vars
       exact ⟨rfl, rfl⟩)
    | (split at $hx:ident)
    | (pmut $hx:ident)
    | (pstep $hx:ident as ⟨xa, xb⟩ hx')))

theorem apply_ejection_to_task_kf {p p1 : repo_pool.RepoPool} {idx : Usize} {pr reason rp now out out1}
    (hx : merge_queue.apply_ejection_to_task p idx pr reason rp now out = ok (p1, out1)) : KeyFrame p p1 := by
  unfold merge_queue.apply_ejection_to_task at hx
  kf_tasks_only hx

theorem verify_merged_issue_closures_kf {p p' : repo_pool.RepoPool} {k closed g now r}
    (hx : task_ops.verify_merged_issue_closures p k closed g now = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.verify_merged_issue_closures at hx
  kf_tasks_only hx

theorem fault_worker_and_release_kf {p p' : repo_pool.RepoPool} {si ti : Usize} {l rp now o}
    (hsi : si.val < p.slots.val.length) (hti : ti.val < p.tasks.val.length)
    (hx : scheduling.fault_worker_and_release p si ti l rp now = ok (o, p')) : KeyFrame p p' := by
  obtain ⟨y, sl, gq, rfl, hsl, -⟩ := fault_worker_and_release_shape hsi hti hx
  exact ⟨wkl_of_core_set (by simpa [slotsCore] using hsl) (fun _ => rfl), rfl⟩

/-! ### 公開 28 遷移 -/

theorem enqueue_task_kf {p p' : repo_pool.RepoPool} {k l par b pri r}
    (hx : task_ops.enqueue_task p k l par b pri = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.enqueue_task at hx
  kf_tasks_only hx

theorem link_pr_to_task_kf {p p' : repo_pool.RepoPool} {k pr r}
    (hx : task_ops.link_pr_to_task p k pr = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.link_pr_to_task at hx
  kf_tasks_only hx

theorem exclude_task_kf {p p' : repo_pool.RepoPool} {k b r}
    (hx : task_ops.exclude_task p k b = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.exclude_task at hx
  kf_tasks_only hx

theorem unexclude_task_kf {p p' : repo_pool.RepoPool} {k b r}
    (hx : task_ops.unexclude_task p k b = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.unexclude_task at hx
  kf_tasks_only hx

theorem reprioritize_task_kf {p p' : repo_pool.RepoPool} {k pri r}
    (hx : task_ops.reprioritize_task p k pri = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.reprioritize_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some idx =>
    dsimp only at hx
    pmut hx
    pstep hx as t1 ht1
    pstep hx as ef hef
    pstep hx as p1 hp1
    have hk := promote_local_recovery_to_global_kf hp1
    pfinish hx
    rw [← hx.2]
    exact hk

theorem set_pool_paused_kf {p p' : repo_pool.RepoPool} {b o}
    (hx : task_ops.set_pool_paused p b = ok (o, p')) : KeyFrame p p' := by
  unfold task_ops.set_pool_paused at hx
  pstep hx as v hv
  pfinish hx
  obtain ⟨-, rfl⟩ := hx
  exact ⟨wkl_of_core (set_pool_paused_loop_core _ _ _ hv), rfl⟩

theorem pause_repo_kf {p p' : repo_pool.RepoPool} {o} (hx : task_ops.pause_repo p = ok (o, p')) : KeyFrame p p' :=
  set_pool_paused_kf (by simpa [task_ops.pause_repo] using hx)

theorem resume_repo_kf {p p' : repo_pool.RepoPool} {o} (hx : task_ops.resume_repo p = ok (o, p')) :
    KeyFrame p p' :=
  set_pool_paused_kf (by simpa [task_ops.resume_repo] using hx)

theorem complete_awaiting_task_manually_kf {p p' : repo_pool.RepoPool} {k r}
    (hx : task_ops.complete_awaiting_task_manually p k = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.complete_awaiting_task_manually at hx
  kf_tasks_only hx

theorem recover_escalated_task_kf {p p' : repo_pool.RepoPool} {k r}
    (hx : task_ops.recover_escalated_task p k = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.recover_escalated_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some idx =>
    simp only at hx
    pidx hx as hi
    pstep hx as b hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
    · pmut hx; pstep hx as rt hrt; pidx hx as hi2; pstep hx as b1 hb1
      pstep hx as ns hns
      pmut hx; pstep hx as b2 hb2
      pstep hx as pool1 hp1
      pfinish hx
      obtain ⟨-, rfl⟩ := hx
      split at hp1
      · have hk := requeue_runnable_task_kf hp1
        exact hk
      · simp only [ok_eq_ok_iff] at hp1
        subst hp1
        exact ⟨rfl, rfl⟩

theorem escalate_task_kf {p p' : repo_pool.RepoPool} {k c r}
    (hx : task_ops.escalate_task p k c = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.escalate_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some idx =>
    simp only at hx
    pidx hx as hi
    pstep hx as ⟨prev, b⟩ hpb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
    pstep hx as reason hreason
    pstep hx as out hout
    pstep hx as ⟨pool1, out1⟩ hp1
    have hk1 : KeyFrame p pool1 := by
      split at hp1
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
        obtain ⟨rfl, -⟩ := hp1
        exact ⟨rfl, rfl⟩
      · pmut hp1
        pstep hp1 as p2 hp2
        have hk2 := release_worker_slot_kf hp2
        pstep hp1 as out2 hout2
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
        obtain ⟨rfl, -⟩ := hp1
        exact hk2
    pstep hx as gq hgq
    pmut hx; pmut hx
    pfinish hx
    obtain ⟨-, rfl⟩ := hx
    exact hk1

theorem complete_escalated_task_kf {p p' : repo_pool.RepoPool} {k r}
    (hx : task_ops.complete_escalated_task p k = ok (r, p')) : KeyFrame p p' := by
  unfold task_ops.complete_escalated_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some idx =>
    simp only at hx
    pidx hx as hi
    pstep hx as b hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
    · pmut hx; pmut hx; pstep hx as rt hrt; pmut hx
      pstep hx as gq hgq
      pstep hx as pool1 hp1
      pfinish hx
      obtain ⟨-, rfl⟩ := hx
      have hk := remove_from_all_local_deques_kf hp1
      exact hk

/-- タスク列を走査するループは、各歩で `{ pool with global_queue := _, tasks := _ }` を次に渡し、終わりにその欄を
返す。したがってスロット列とリポジトリキーは元のまま。 -/
theorem tick_cooldown_loop_frame (p : repo_pool.RepoPool) (now out) (i : Usize) {rk mw sl gq ts pa o}
    (hx : task_ops.tick_cooldown_loop p now out i = ok (rk, mw, sl, gq, ts, pa, o)) :
    sl = p.slots ∧ rk = p.repo_key := by
  unfold task_ops.tick_cooldown_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    pstep hx as ⟨gpq, v, o1⟩ hgv
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have := tick_cooldown_loop_frame _ now o1 i2 hx
    exact this
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, -, rfl, -⟩ := hx
    exact ⟨rfl, rfl⟩
termination_by Usize.max - i.val
decreasing_by scalar_tac

theorem tick_cooldown_kf {p p' : repo_pool.RepoPool} {now o}
    (hx : task_ops.tick_cooldown p now = ok (o, p')) : KeyFrame p p' := by
  unfold task_ops.tick_cooldown at hx
  pstep hx as out hout
  pstep hx as ⟨rk, mw, sl, gq, ts, pa, o1⟩ hl
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  obtain ⟨rfl, rfl⟩ := tick_cooldown_loop_frame p now out 0#usize hl
  exact ⟨rfl, rfl⟩

theorem promote_stale_prs_loop_rk (p : repo_pool.RepoPool) (thr now out) (i : Usize) {rk mw sl gq ts pa o}
    (hx : task_ops.promote_stale_prs_loop p thr now out i = ok (rk, mw, sl, gq, ts, pa, o)) : rk = p.repo_key := by
  unfold task_ops.promote_stale_prs_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    pstep hx as ⟨v, o1⟩ hv
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have := promote_stale_prs_loop_rk _ thr now o1 i2 hx
    exact this
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    exact hx.1.symm
termination_by Usize.max - i.val
decreasing_by scalar_tac

theorem promote_stale_prs_kf {p p' : repo_pool.RepoPool} {thr now o}
    (hx : task_ops.promote_stale_prs p thr now = ok (o, p')) : KeyFrame p p' := by
  unfold task_ops.promote_stale_prs at hx
  pstep hx as out hout
  pstep hx as ⟨rk, mw, sl, gq, ts, pa, o1⟩ hl
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  exact ⟨wks_of_coreEq (promote_stale_prs_loop_core p thr now out 0#usize hl),
    promote_stale_prs_loop_rk p thr now out 0#usize hl⟩

theorem verify_fencing_and_complete_kf {p p' : repo_pool.RepoPool} {k ep closed now r}
    (hx : fencing.verify_fencing_and_complete p k ep closed now = ok (r, p')) : KeyFrame p p' := by
  unfold fencing.verify_fencing_and_complete at hx
  pstep hx as r0 hr0
  pstep hx as cf hcf
  split at hx
  · pstep hx as o ho
    cases o with
    | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
    | some idx =>
      simp only at hx
      pidx hx as hi
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
      · pstep hx as ac hac
        pmut hx
        pstep hx as p1 hp1
        have hk := release_worker_slot_kf hp1
        repeat' (first
          | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact hk)
          | (split at hx)
          | (pmut hx)
          | (pstep hx as x hx'))
  · pfinish hx
    obtain ⟨-, rfl⟩ := hx
    exact ⟨rfl, rfl⟩

theorem verify_fencing_and_update_status_kf {p p' : repo_pool.RepoPool} {k ep now r}
    (hx : fencing.verify_fencing_and_update_status p k ep now = ok (r, p')) : KeyFrame p p' := by
  unfold fencing.verify_fencing_and_update_status at hx
  kf_tasks_only hx

theorem on_merge_queue_entered_kf {p p' : repo_pool.RepoPool} {pr obs r}
    (hx : merge_queue.on_merge_queue_entered p pr obs = ok (r, p')) : KeyFrame p p' := by
  unfold merge_queue.on_merge_queue_entered at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some idx =>
    simp only at hx
    pstep hx as out hout
    pidx hx as hi
    pstep hx as b hb
    split at hx
    · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
    · pstep hx as ⟨b1, p1, out1⟩ hp1
      have hk := transition_task_to_merge_queue_kf hp1
      split at hx
      · pmut hx
        pstep hx as t2 ht2
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl⟩ := hx
        exact hk
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl⟩ := hx
        exact hk

theorem on_merge_queue_merged_kf {p p' : repo_pool.RepoPool} {pr closed now r}
    (hx : merge_queue.on_merge_queue_merged p pr closed now = ok (r, p')) : KeyFrame p p' := by
  unfold merge_queue.on_merge_queue_merged at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some idx =>
    simp only at hx
    pstep hx as out hout
    pstep hx as ⟨p1, out1⟩ hp1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    rw [← hx.2]
    exact transition_task_to_merged_kf hp1

theorem on_merge_queue_ejected_kf {p p' : repo_pool.RepoPool} {pr reason rp now r}
    (hx : merge_queue.on_merge_queue_ejected p pr reason rp now = ok (r, p')) : KeyFrame p p' := by
  unfold merge_queue.on_merge_queue_ejected at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some idx =>
    simp only at hx
    pidx hx as hi
    pstep hx as b hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
    · pstep hx as out hout
      pstep hx as ⟨p1, out1⟩ hej
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      rw [← hx.2]
      exact apply_ejection_to_task_kf hej

theorem schedule_next_kf {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (hx : scheduling.schedule_next p w hb gp e now = ok (r, p', e')) : KeyFrame p p' := by
  unfold scheduling.schedule_next at hx
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, rfl⟩ := hx; exact ⟨rfl, rfl⟩)
    | exact assign_task_to_slot_kf hx
    | (split at hx)
    | (pstep hx as x hx'))

theorem steal_task_kf {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (hx : scheduling.steal_task p w hb gp e now = ok (r, p', e')) : KeyFrame p p' := by
  unfold scheduling.steal_task at hx
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, rfl⟩ := hx; exact ⟨rfl, rfl⟩)
    | exact assign_task_to_slot_kf hx
    | (split at hx)
    | (pstep hx as x hx'))

theorem recover_faulted_worker_loop_frame (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (i : Usize)
    {r rk mw sl gq ts pa}
    (hx : repo_pool.RepoPool.recover_faulted_worker_loop p w i = ok (r, rk, mw, sl, gq, ts, pa)) :
    wkl sl = wkl p.slots ∧ rk = p.repo_key := by
  unfold repo_pool.RepoPool.recover_faulted_worker_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    split at hx
    · pstep hx as b1 hb1
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, -, rfl, -⟩ := hx
        exact ⟨rfl, rfl⟩
      · pmut hx; pmut hx
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, -, rfl, -⟩ := hx
        exact ⟨wkl_set _ _ _ (fun _ => rfl), rfl⟩
    · pstep hx as i2 hi2
      have hi2' := uadd_eq_ok hi2
      exact recover_faulted_worker_loop_frame p w i2 hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, -, rfl, -⟩ := hx
    exact ⟨rfl, rfl⟩
termination_by p.slots.val.length - i.val
decreasing_by scalar_tac

theorem recover_faulted_worker_kf {p p' : repo_pool.RepoPool} {w r}
    (hx : repo_pool.RepoPool.recover_faulted_worker p w = ok (r, p')) : KeyFrame p p' := by
  unfold repo_pool.RepoPool.recover_faulted_worker at hx
  pstep hx as ⟨r0, rk, mw, sl, gq, ts, pa⟩ hl
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  obtain ⟨h1, h2⟩ := recover_faulted_worker_loop_frame p w 0#usize hl
  exact ⟨h1, h2⟩

theorem enqueue_local_task_kf {p p' : repo_pool.RepoPool} {w k r}
    (hx : repo_pool.RepoPool.enqueue_local_task p w k = ok (r, p')) : KeyFrame p p' := by
  unfold repo_pool.RepoPool.enqueue_local_task at hx
  pstep hx as ⟨rk, mw, sl, gq, ts, pa, si⟩ hl
  obtain ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩ := enqueue_local_task_loop0_eq p w none 0#usize hl
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx
       first
         | exact ⟨rfl, rfl⟩
         | exact ⟨wkl_set _ _ _ (fun _ => rfl), rfl⟩)
    | (split at hx)
    | (pmut hx)
    | (pstep hx as x hx'))

/-- `max_workers` の再読込の後に残るワーカーキーは、すべて再読込前から存在していたもの（順序が保たれるとは限らない。
稼働スロットを先に、非稼働スロットを後に並べ直す）。リポジトリキーは変えない。 -/
theorem apply_max_workers_reload_keys {p p' : repo_pool.RepoPool} {m r}
    (hx : decision.apply_max_workers_reload p m = ok (r, p')) :
    (∀ w ∈ wks p', w ∈ wks p) ∧ p'.repo_key = p.repo_key := by
  unfold decision.apply_max_workers_reload at hx
  pstep hx as r0 hr0
  pstep hx as cf hcf
  cases cf with
  | Break res =>
    simp only at hx
    pfinish hx
    obtain ⟨-, rfl⟩ := hx
    exact ⟨fun w hw => hw, rfl⟩
  | Continue u =>
    simp only at hx
    pstep hx as lim hlim
    split at hx
    · pstep hx as k0 hk0
      pstep hx as ⟨g1, k1⟩ hk1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl⟩ := hx
      refine ⟨?_, rfl⟩
      have e0 := reload_loop0_core p.slots _ 0#usize hk0
      have e1 := reload_loop1_core p.slots p.global_queue lim k0 0#usize hk1
      intro w hw
      have hw' : w ∈ ((k1.val.map slotCore).map SCore.wk) := by
        simpa [wks, wkl_eq_core] using hw
      rw [e1, e0] at hw'
      simp only [List.map_append, List.mem_append] at hw'
      have hmem : w ∈ ((p.slots.val.map slotCore).map SCore.wk) := by
        rcases hw' with (hw' | hw') | hw'
        · simp at hw'
        · obtain ⟨s, hs, rfl⟩ := List.mem_map.mp hw'
          exact List.mem_map.mpr ⟨s, List.mem_of_mem_drop (List.mem_of_mem_filter hs), rfl⟩
        · obtain ⟨s, hs, rfl⟩ := List.mem_map.mp hw'
          exact List.mem_map.mpr ⟨s, List.mem_of_mem_drop (List.mem_of_mem_filter (List.mem_of_mem_take hs)), rfl⟩
      simpa [wks, wkl_eq_core] using hmem
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl⟩ := hx
      exact ⟨fun w hw => hw, rfl⟩

/-! ### 複合 3 遷移 -/

theorem evaluate_idle_or_completed_grace_kf {p p' : repo_pool.RepoPool} {si ti : Usize} {l hbp rp now o}
    (hsi : si.val < p.slots.val.length) (hti : ti.val < p.tasks.val.length)
    (hx : scheduling.evaluate_idle_or_completed_grace p si ti l hbp rp now = ok (o, p')) : KeyFrame p p' := by
  unfold scheduling.evaluate_idle_or_completed_grace at hx
  split at hx
  · pall hx
    obtain ⟨-, rfl⟩ := hx
    exact ⟨rfl, rfl⟩
  · pstep hx as b hb
    split at hx
    · exact fault_worker_and_release_kf hsi hti hx
    · pall hx
      obtain ⟨-, rfl⟩ := hx
      exact ⟨rfl, rfl⟩

set_option maxHeartbeats 1000000 in
theorem evaluate_heartbeat_kf {p p' : repo_pool.RepoPool} {w sig hbp rp now r}
    (hx : scheduling.evaluate_heartbeat p w sig hbp rp now = ok (r, p')) : KeyFrame p p' := by
  unfold scheduling.evaluate_heartbeat at hx
  pstep hx as o ho
  obtain ⟨hs1, -⟩ := find_slot_index_ok _ _ ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
  | some si =>
    obtain ⟨hsi, -⟩ := hs1 si rfl
    simp only at hx
    pidx hx as hsi0
    pstep hx as b hb
    split at hx
    swap
    · pall hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
    split at hx
    · pall hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
    rename_i k hk
    pstep hx as o1 ho1
    cases o1 with
    | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
    | some ti =>
      simp only at hx
      pidx hx as hti
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
      rename_i l hl
      repeat' (first
        | (pall hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩)
        | (pstep hx as ⟨o2, p2⟩ hf; pall hx; obtain ⟨-, rfl⟩ := hx; exact fault_worker_and_release_kf hsi hti hf)
        | (pstep hx as ⟨o2, p2⟩ hf; pall hx; obtain ⟨-, rfl⟩ := hx;
           exact evaluate_idle_or_completed_grace_kf hsi hti hf)
        | pstep hx as ⟨xa, xb⟩ hxx
        | split at hx)

theorem schedule_and_steal_loop_kf (p : repo_pool.RepoPool) (hb gp) (e : fencing_epoch.FencingEpoch) (now total)
    (i : Usize) {r p' e'}
    (hx : scheduling.schedule_and_steal_loop p hb gp e now total i = ok (r, p', e')) : KeyFrame p p' := by
  unfold scheduling.schedule_and_steal_loop at hx
  dsimp only at hx
  split at hx
  · pstep hx as bc hbc
    pstep hx as cap hcap
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, rfl⟩ := hx
      exact ⟨rfl, rfl⟩
    pidx hx as hii
    pstep hx as b hb0
    split at hx
    · pstep hx as ⟨r1, p1, e1⟩ hs1
      have k1 := schedule_next_kf hs1
      have hl1 := (schedule_next_frame hs1).slots_len
      pstep hx as cf hcf
      cases cf with
      | Continue val =>
        simp only at hx
        pstep hx as b1 hb1
        pstep hx as t1 ht1
        split at hx
        · pstep hx as i4 hi4
          have hi4' := uadd_eq_ok hi4
          exact k1.trans (schedule_and_steal_loop_kf p1 hb gp e1 now t1 i4 hx)
        · pstep hx as bc1 hbc1
          pstep hx as cap1 hcap1
          split at hx
          · pstep hx as ⟨r2, p2, e2⟩ hs2
            have k2 := steal_task_kf hs2
            have hl2 := (steal_task_frame hs2).slots_len
            pstep hx as cf1 hcf1
            cases cf1 with
            | Continue val1 =>
              simp only at hx
              pstep hx as t2 ht2
              pstep hx as i6 hi6
              have hi6' := uadd_eq_ok hi6
              exact (k1.trans k2).trans (schedule_and_steal_loop_kf p2 hb gp e2 now t2 i6 hx)
            | Break res =>
              simp only at hx
              pfinish hx
              obtain ⟨-, rfl, rfl⟩ := hx
              exact k1.trans k2
          · pstep hx as i6 hi6
            have hi6' := uadd_eq_ok hi6
            exact k1.trans (schedule_and_steal_loop_kf p1 hb gp e1 now t1 i6 hx)
      | Break res =>
        simp only at hx
        pfinish hx
        obtain ⟨-, rfl, rfl⟩ := hx
        exact k1
    · pstep hx as i4 hi4
      have hi4' := uadd_eq_ok hi4
      exact schedule_and_steal_loop_kf p hb gp e now total i4 hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, rfl⟩ := hx
    exact ⟨rfl, rfl⟩
termination_by p.slots.val.length - i.val
decreasing_by all_goals scalar_tac

theorem schedule_and_steal_kf {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {hb gp now r}
    (hx : scheduling.schedule_and_steal p hb gp e now = ok (r, p', e')) : KeyFrame p p' := by
  unfold scheduling.schedule_and_steal at hx
  repeat' (first
    | (pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact ⟨rfl, rfl⟩)
    | (pstep hx as t ht; exact schedule_and_steal_loop_kf p hb gp e now t 0#usize hx)
    | (split at hx)
    | (pstep hx as x hx'))

theorem update_existing_task_metadata_kf {p p1 : repo_pool.RepoPool} {i : Usize} {obs nl out out1}
    (hx : merge_queue.update_existing_task_metadata p i obs nl out = ok (p1, out1)) : KeyFrame p p1 := by
  unfold merge_queue.update_existing_task_metadata at hx
  pidx hx as hi
  pstep hx as b hb
  pstep hx as v hv
  pmut hx
  pstep hx as t2 ht2
  pstep hx as b1 hb1
  pstep hx as v1 hv1
  pstep hx as v2 hv2
  pstep hx as ⟨v3, o1⟩ hv3
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨rfl, -⟩ := hx; exact ⟨rfl, rfl⟩
  · pidx hx as hi5
    pstep hx as b3 hb3
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨rfl, -⟩ := hx; exact ⟨rfl, rfl⟩
    · pstep hx as b4 hb4
      split at hx
      · pmut hx
        pidx hx as hi6
        pstep hx as pt hpt
        pstep hx as o2 ho2
        pstep hx as pool1 hp1
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨rfl, -⟩ := hx
        have := promote_local_recovery_to_global_kf hp1
        exact this
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨rfl, -⟩ := hx; exact ⟨rfl, rfl⟩

set_option maxHeartbeats 2000000 in
theorem sync_task_blocked_state_kf {p p1 : repo_pool.RepoPool} {i : Usize} {obs out out1}
    (hx : merge_queue.sync_task_blocked_state p i obs out = ok (p1, out1)) : KeyFrame p p1 := by
  unfold merge_queue.sync_task_blocked_state at hx
  pidx hx as hi
  pstep hx as b hb
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨rfl, -⟩ := hx; exact ⟨rfl, rfl⟩
  pstep hx as nb hnb
  pmut hx
  pidx hx as hi2
  pstep hx as b1 hb1
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨rfl, -⟩ := hx; exact ⟨rfl, rfl⟩)
    | (pmut hx; pstep hx as p2 hp2; pstep hx as o2 ho2; simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx;
       obtain ⟨rfl, -⟩ := hx; have := requeue_runnable_task_kf hp2; exact this)
    | (pmut hx; pstep hx as g hg; pstep hx as o2 ho2; simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx;
       obtain ⟨rfl, -⟩ := hx; exact ⟨rfl, rfl⟩)
    | (split at hx)
    | (pstep hx as xx hxx))

theorem apply_observed_state_kf {p p1 : repo_pool.RepoPool} {i : Usize} {obs rp g now out r out1}
    (hx : merge_queue.apply_observed_state p i obs rp g now out = ok (r, p1, out1)) : KeyFrame p p1 := by
  unfold merge_queue.apply_observed_state at hx
  pidx hx as hi
  split at hx
  · pstep hx as b hb
    split at hx
    · pstep hx as ⟨r0, q1⟩ hq1
      have k := verify_merged_issue_closures_kf hq1
      pstep hx as cf hcf
      cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact k)
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, -⟩ := hx
      exact ⟨rfl, rfl⟩
  · pstep hx as ⟨b0, q1, o1⟩ hq1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, -⟩ := hx
    exact transition_task_to_merge_queue_kf hq1
  · pstep hx as b hb
    split at hx
    · pstep hx as ⟨r0, q1⟩ hq1
      have k := verify_merged_issue_closures_kf hq1
      pstep hx as cf hcf
      cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact k)
    · pstep hx as ⟨q1, o1⟩ hq1
      have k1 := transition_task_to_merged_kf hq1
      pidx hx as hi1
      pstep hx as b1 hb1
      split at hx
      · pstep hx as ⟨r0, q2⟩ hq2
        have k2 := verify_merged_issue_closures_kf hq2
        pstep hx as cf hcf
        cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact k1.trans k2)
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, -⟩ := hx
        exact k1
  · pstep hx as b hb
    split at hx
    · split at hx
      · pfinish hx
        obtain ⟨-, rfl, -⟩ := hx
        exact ⟨rfl, rfl⟩
      · pstep hx as ⟨q1, o1⟩ hq1
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, -⟩ := hx
        exact apply_ejection_to_task_kf hq1
    · pfinish hx
      obtain ⟨-, rfl, -⟩ := hx
      exact ⟨rfl, rfl⟩

set_option maxHeartbeats 1000000 in
theorem apply_observation_to_existing_kf {p p' : repo_pool.RepoPool} {i : Usize} {obs rp g now r}
    (hx : merge_queue.apply_observation_to_existing p i obs rp g now = ok (r, p')) : KeyFrame p p' := by
  unfold merge_queue.apply_observation_to_existing at hx
  pidx hx as hi
  pstep hx as b hb
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
  pstep hx as b1 hb1
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
  pstep hx as b2 hb2
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
  pstep hx as b3 hb3
  pstep hx as nl hnl
  pstep hx as b4 hb4
  split at hx
  · split at hx
    · pstep hx as out0 hout0
      pstep hx as ⟨p1, o1⟩ h1
      pstep hx as ⟨p2, o2⟩ h2
      pstep hx as ⟨r3, p3, o3⟩ h3
      have k3 := ((update_existing_task_metadata_kf h1).trans (sync_task_blocked_state_kf h2)).trans
        (apply_observed_state_kf h3)
      pstep hx as cf hcf
      cases cf with
      | Continue v =>
        simp only at hx
        pstep hx as ⟨p4, o4⟩ h4
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        rw [← hx.2]
        exact k3.trans (sync_task_blocked_state_kf h4)
      | Break v =>
        simp only at hx
        pfinish hx
        rw [← hx.2]
        exact k3
    · pstep hx as b5 hb5
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
      pstep hx as out0 hout0
      pstep hx as ⟨p1, o1⟩ h1
      pstep hx as ⟨p2, o2⟩ h2
      pstep hx as ⟨r3, p3, o3⟩ h3
      have k3 := ((update_existing_task_metadata_kf h1).trans (sync_task_blocked_state_kf h2)).trans
        (apply_observed_state_kf h3)
      pstep hx as cf hcf
      cases cf with
      | Continue v =>
        simp only at hx
        pstep hx as ⟨p4, o4⟩ h4
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        rw [← hx.2]
        exact k3.trans (sync_task_blocked_state_kf h4)
      | Break v =>
        simp only at hx
        pfinish hx
        rw [← hx.2]
        exact k3
  · pstep hx as b5 hb5
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
    split at hx
    · pstep hx as out0 hout0
      pstep hx as ⟨p1, o1⟩ h1
      pstep hx as ⟨p2, o2⟩ h2
      pstep hx as ⟨r3, p3, o3⟩ h3
      have k3 := ((update_existing_task_metadata_kf h1).trans (sync_task_blocked_state_kf h2)).trans
        (apply_observed_state_kf h3)
      pstep hx as cf hcf
      cases cf with
      | Continue v =>
        simp only at hx
        pstep hx as ⟨p4, o4⟩ h4
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        rw [← hx.2]
        exact k3.trans (sync_task_blocked_state_kf h4)
      | Break v =>
        simp only at hx
        pfinish hx
        rw [← hx.2]
        exact k3
    · pstep hx as b6 hb6
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
      pstep hx as out0 hout0
      pstep hx as ⟨p1, o1⟩ h1
      pstep hx as ⟨p2, o2⟩ h2
      pstep hx as ⟨r3, p3, o3⟩ h3
      have k3 := ((update_existing_task_metadata_kf h1).trans (sync_task_blocked_state_kf h2)).trans
        (apply_observed_state_kf h3)
      pstep hx as cf hcf
      cases cf with
      | Continue v =>
        simp only at hx
        pstep hx as ⟨p4, o4⟩ h4
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        rw [← hx.2]
        exact k3.trans (sync_task_blocked_state_kf h4)
      | Break v =>
        simp only at hx
        pfinish hx
        rw [← hx.2]
        exact k3

set_option maxHeartbeats 1000000 in
theorem apply_github_observation_kf {p p' : repo_pool.RepoPool} {k obs rp g now r}
    (hx : merge_queue.apply_github_observation p k obs rp g now = ok (r, p')) : KeyFrame p p' := by
  unfold merge_queue.apply_github_observation at hx
  split at hx
  · pstep hx as b hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
    pstep hx as ⟨o, bp⟩ hobp
    pstep hx as t ht
    pstep hx as b1 hb1
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
    split at hx
    · pstep hx as ⟨oghs, b2⟩ hob
      pstep hx as t1 ht1
      pstep hx as b3 hb3
      pstep hx as t2 ht2
      pstep hx as v hv
      pstep hx as b5 hb5
      pstep hx as gpq hgpq
      pstep hx as oe hoe
      pstep hx as oe1 hoe1
      pstep hx as ⟨rr, q1, o3⟩ hq1
      have hk := apply_observed_state_kf hq1
      pstep hx as cf hcf
      cases cf <;> (simp only at hx; pfinish hx; rw [← hx.2]; exact ⟨hk.1, hk.2⟩)
    · pstep hx as b2 hb2
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact ⟨rfl, rfl⟩
      pstep hx as ⟨oghs, b3⟩ hob
      pstep hx as t1 ht1
      pstep hx as b4 hb4
      pstep hx as t2 ht2
      pstep hx as v hv
      pstep hx as b5 hb5
      pstep hx as gpq hgpq
      pstep hx as oe hoe
      pstep hx as oe1 hoe1
      pstep hx as oe2 hoe2
      pstep hx as ⟨rr, q1, o3⟩ hq1
      have hk := apply_observed_state_kf hq1
      pstep hx as cf hcf
      cases cf <;> (simp only at hx; pfinish hx; rw [← hx.2]; exact ⟨hk.1, hk.2⟩)
  · pstep hx as o ho
    cases o with
    | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact ⟨rfl, rfl⟩
    | some idx =>
      simp only at hx
      exact apply_observation_to_existing_kf hx

/-! ### `register_worker` を除く 28 遷移と `NoNewWorkers` -/

/-- プール単位の歩みが新しい `WorkerKey` を持ち込まない。 -/
def NoNewWorkers (p p' : repo_pool.RepoPool) : Prop := ∀ w ∈ wks p', w ∈ wks p

/-- 公開 29 遷移から `RepoPool::register_worker` だけを除いた 28 遷移の成功ステップ（関数の同一性で分ける）。

「成功」は抽出モデルの外側の `ok`（パニックや容量超過による `fail` でないこと）を指し、Rust の `Ok` とは区別する。
外側の `ok` の中身が Rust のドメインエラーである場合（例：`schedule_and_steal` が `EpochOverflow` で元の状態・割当なしを
返す場合）も、返された状態への歩みとしてこの関係に含める。保存証明はこれらの場合も網羅する。 -/
inductive PoolStep : repo_pool.RepoPool → fencing_epoch.FencingEpoch → repo_pool.RepoPool →
    fencing_epoch.FencingEpoch → Prop
  | enqueue_task {p p' e k l par b pri r} :
      task_ops.enqueue_task p k l par b pri = ok (r, p') → PoolStep p e p' e
  | link_pr_to_task {p p' e k pr r} : task_ops.link_pr_to_task p k pr = ok (r, p') → PoolStep p e p' e
  | exclude_task {p p' e k b r} : task_ops.exclude_task p k b = ok (r, p') → PoolStep p e p' e
  | unexclude_task {p p' e k b r} : task_ops.unexclude_task p k b = ok (r, p') → PoolStep p e p' e
  | reprioritize_task {p p' e k pri r} : task_ops.reprioritize_task p k pri = ok (r, p') → PoolStep p e p' e
  | set_pool_paused {p p' e b o} : task_ops.set_pool_paused p b = ok (o, p') → PoolStep p e p' e
  | pause_repo {p p' e o} : task_ops.pause_repo p = ok (o, p') → PoolStep p e p' e
  | resume_repo {p p' e o} : task_ops.resume_repo p = ok (o, p') → PoolStep p e p' e
  | complete_awaiting_task_manually {p p' e k r} :
      task_ops.complete_awaiting_task_manually p k = ok (r, p') → PoolStep p e p' e
  | recover_escalated_task {p p' e k r} : task_ops.recover_escalated_task p k = ok (r, p') → PoolStep p e p' e
  | escalate_task {p p' e k c r} : task_ops.escalate_task p k c = ok (r, p') → PoolStep p e p' e
  | complete_escalated_task {p p' e k r} : task_ops.complete_escalated_task p k = ok (r, p') → PoolStep p e p' e
  | verify_merged_issue_closures {p p' e k closed g now r} :
      task_ops.verify_merged_issue_closures p k closed g now = ok (r, p') → PoolStep p e p' e
  | tick_cooldown {p p' e now o} : task_ops.tick_cooldown p now = ok (o, p') → PoolStep p e p' e
  | promote_stale_prs {p p' e thr now o} : task_ops.promote_stale_prs p thr now = ok (o, p') → PoolStep p e p' e
  | verify_fencing_and_complete {p p' e k ep closed now r} :
      fencing.verify_fencing_and_complete p k ep closed now = ok (r, p') → PoolStep p e p' e
  | verify_fencing_and_update_status {p p' e k ep now r} :
      fencing.verify_fencing_and_update_status p k ep now = ok (r, p') → PoolStep p e p' e
  | on_merge_queue_entered {p p' e pr obs r} :
      merge_queue.on_merge_queue_entered p pr obs = ok (r, p') → PoolStep p e p' e
  | on_merge_queue_merged {p p' e pr closed now r} :
      merge_queue.on_merge_queue_merged p pr closed now = ok (r, p') → PoolStep p e p' e
  | on_merge_queue_ejected {p p' e pr reason rp now r} :
      merge_queue.on_merge_queue_ejected p pr reason rp now = ok (r, p') → PoolStep p e p' e
  | schedule_next {p p' e e' w hb gp now r} :
      scheduling.schedule_next p w hb gp e now = ok (r, p', e') → PoolStep p e p' e'
  | steal_task {p p' e e' w hb gp now r} :
      scheduling.steal_task p w hb gp e now = ok (r, p', e') → PoolStep p e p' e'
  | recover_faulted_worker {p p' e w r} :
      repo_pool.RepoPool.recover_faulted_worker p w = ok (r, p') → PoolStep p e p' e
  | enqueue_local_task {p p' e w k r} :
      repo_pool.RepoPool.enqueue_local_task p w k = ok (r, p') → PoolStep p e p' e
  | apply_max_workers_reload {p p' e m r} :
      decision.apply_max_workers_reload p m = ok (r, p') → PoolStep p e p' e
  | apply_github_observation {p p' e k obs rp g now r} :
      merge_queue.apply_github_observation p k obs rp g now = ok (r, p') → PoolStep p e p' e
  | schedule_and_steal {p p' e e' hb gp now r} :
      scheduling.schedule_and_steal p hb gp e now = ok (r, p', e') → PoolStep p e p' e'
  | evaluate_heartbeat {p p' e w sig hbp rp now r} :
      scheduling.evaluate_heartbeat p w sig hbp rp now = ok (r, p') → PoolStep p e p' e

/-- 28 遷移はどれも公開 29 遷移の成功ステップである。 -/
theorem poolStep_step {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} (hs : PoolStep p e p' e') :
    Step p e p' e' := by
  cases hs with
  | enqueue_task hx => exact .basic (.enqueue_task hx)
  | link_pr_to_task hx => exact .basic (.link_pr_to_task hx)
  | exclude_task hx => exact .basic (.exclude_task hx)
  | unexclude_task hx => exact .basic (.unexclude_task hx)
  | reprioritize_task hx => exact .basic (.reprioritize_task hx)
  | set_pool_paused hx => exact .basic (.set_pool_paused hx)
  | pause_repo hx => exact .basic (.pause_repo hx)
  | resume_repo hx => exact .basic (.resume_repo hx)
  | complete_awaiting_task_manually hx => exact .basic (.complete_awaiting_task_manually hx)
  | recover_escalated_task hx => exact .basic (.recover_escalated_task hx)
  | escalate_task hx => exact .basic (.escalate_task hx)
  | complete_escalated_task hx => exact .basic (.complete_escalated_task hx)
  | verify_merged_issue_closures hx => exact .basic (.verify_merged_issue_closures hx)
  | tick_cooldown hx => exact .basic (.tick_cooldown hx)
  | promote_stale_prs hx => exact .basic (.promote_stale_prs hx)
  | verify_fencing_and_complete hx => exact .basic (.verify_fencing_and_complete hx)
  | verify_fencing_and_update_status hx => exact .basic (.verify_fencing_and_update_status hx)
  | on_merge_queue_entered hx => exact .basic (.on_merge_queue_entered hx)
  | on_merge_queue_merged hx => exact .basic (.on_merge_queue_merged hx)
  | on_merge_queue_ejected hx => exact .basic (.on_merge_queue_ejected hx)
  | schedule_next hx => exact .basic (.schedule_next hx)
  | steal_task hx => exact .basic (.steal_task hx)
  | recover_faulted_worker hx => exact .basic (.recover_faulted_worker hx)
  | enqueue_local_task hx => exact .basic (.enqueue_local_task hx)
  | apply_max_workers_reload hx => exact .basic (.apply_max_workers_reload hx)
  | apply_github_observation hx => exact .apply_github_observation hx
  | schedule_and_steal hx => exact .schedule_and_steal hx
  | evaluate_heartbeat hx => exact .evaluate_heartbeat hx

/-- `register_worker` を除く 28 遷移は、新しい `WorkerKey` を持ち込まず、リポジトリキーを変えない。 -/
theorem poolStep_keys {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (hs : PoolStep p e p' e') : NoNewWorkers p p' ∧ p'.repo_key = p.repo_key := by
  have eqk : KeyFrame p p' → NoNewWorkers p p' ∧ p'.repo_key = p.repo_key :=
    fun h => ⟨fun w hw => h.1 ▸ hw, h.2⟩
  cases hs with
  | enqueue_task hx => exact eqk (enqueue_task_kf hx)
  | link_pr_to_task hx => exact eqk (link_pr_to_task_kf hx)
  | exclude_task hx => exact eqk (exclude_task_kf hx)
  | unexclude_task hx => exact eqk (unexclude_task_kf hx)
  | reprioritize_task hx => exact eqk (reprioritize_task_kf hx)
  | set_pool_paused hx => exact eqk (set_pool_paused_kf hx)
  | pause_repo hx => exact eqk (pause_repo_kf hx)
  | resume_repo hx => exact eqk (resume_repo_kf hx)
  | complete_awaiting_task_manually hx => exact eqk (complete_awaiting_task_manually_kf hx)
  | recover_escalated_task hx => exact eqk (recover_escalated_task_kf hx)
  | escalate_task hx => exact eqk (escalate_task_kf hx)
  | complete_escalated_task hx => exact eqk (complete_escalated_task_kf hx)
  | verify_merged_issue_closures hx => exact eqk (verify_merged_issue_closures_kf hx)
  | tick_cooldown hx => exact eqk (tick_cooldown_kf hx)
  | promote_stale_prs hx => exact eqk (promote_stale_prs_kf hx)
  | verify_fencing_and_complete hx => exact eqk (verify_fencing_and_complete_kf hx)
  | verify_fencing_and_update_status hx => exact eqk (verify_fencing_and_update_status_kf hx)
  | on_merge_queue_entered hx => exact eqk (on_merge_queue_entered_kf hx)
  | on_merge_queue_merged hx => exact eqk (on_merge_queue_merged_kf hx)
  | on_merge_queue_ejected hx => exact eqk (on_merge_queue_ejected_kf hx)
  | schedule_next hx => exact eqk (schedule_next_kf hx)
  | steal_task hx => exact eqk (steal_task_kf hx)
  | recover_faulted_worker hx => exact eqk (recover_faulted_worker_kf hx)
  | enqueue_local_task hx => exact eqk (enqueue_local_task_kf hx)
  | apply_max_workers_reload hx => exact apply_max_workers_reload_keys hx
  | apply_github_observation hx => exact eqk (apply_github_observation_kf hx)
  | schedule_and_steal hx => exact eqk (schedule_and_steal_kf hx)
  | evaluate_heartbeat hx => exact eqk (evaluate_heartbeat_kf hx)

/-- `register_worker` を除く 28 遷移は、新しい `WorkerKey` を持ち込まない。 -/
theorem poolStep_noNewWorkers {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (hs : PoolStep p e p' e') : NoNewWorkers p p' :=
  (poolStep_keys hs).1

end WorkstealDomainProofs

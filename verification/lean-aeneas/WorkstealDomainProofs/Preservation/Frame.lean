import WorkstealDomainProofs.Preservation.CoreUpdate
import WorkstealDomainProofs.Spec.PSpec

/-! 核を変えない遷移（フレーム遷移）の `WellFormed` 保存。

除外フラグ・優先度・キュー・deque・一時停止・リースの活動時刻だけを変える遷移は、`wellFormed_congr` で閉じる。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 抽出コードがループの戻り値として返すプール欄のタプルを、プールに組み直す。 -/
def poolOf (x : repo_key.RepoKey × max_workers.MaxWorkers × alloc.vec.Vec worker_slot.WorkerSlot ×
    global_priority_queue.GlobalPriorityQueue × alloc.vec.Vec task.Task × Bool) : repo_pool.RepoPool :=
  { repo_key := x.1, max_workers := x.2.1, slots := x.2.2.1, global_queue := x.2.2.2.1, tasks := x.2.2.2.2.1,
    paused := x.2.2.2.2.2 }

/-- 核フレーム：タスク列の核・スロット列の核・`max_workers` が等しい。 -/
structure CoreEq (p p' : repo_pool.RepoPool) : Prop where
  tasks : tasksCore p' = tasksCore p
  slots : slotsCore p' = slotsCore p
  mw : p'.max_workers = p.max_workers

theorem CoreEq.refl (p : repo_pool.RepoPool) : CoreEq p p := ⟨rfl, rfl, rfl⟩

theorem CoreEq.trans {p q r : repo_pool.RepoPool} (h1 : CoreEq p q) (h2 : CoreEq q r) : CoreEq p r :=
  ⟨h2.tasks.trans h1.tasks, h2.slots.trans h1.slots, h2.mw.trans h1.mw⟩

theorem CoreEq.wf {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (hc : CoreEq p p')
    (h : WellFormed p e) : WellFormed p' e :=
  wellFormed_congr hc.tasks hc.slots hc.mw h

/-- タスク 1 件を核の同じタスクに置き換えても核は変わらない。 -/
theorem tasksCore_set {p : repo_pool.RepoPool} {i : Usize} {x : task.Task}
    (h : ∀ hi : i.val < p.tasks.val.length, taskCore x = taskCore p.tasks.val[i.val]) :
    tasksCore { p with tasks := p.tasks.set i x } = tasksCore p := by
  simp only [tasksCore, alloc.vec.Vec.set_val_eq]
  exact map_set_of_eq _ _ _ _ h

theorem slotsCore_set {p : repo_pool.RepoPool} {i : Usize} {x : worker_slot.WorkerSlot}
    (h : ∀ hi : i.val < p.slots.val.length, slotCore x = slotCore p.slots.val[i.val]) :
    slotsCore { p with slots := p.slots.set i x } = slotsCore p := by
  simp only [slotsCore, alloc.vec.Vec.set_val_eq]
  exact map_set_of_eq _ _ _ _ h

/-- 全 deque からの除去は核を変えない。 -/
theorem remove_from_all_local_deques_loop_core (p : repo_pool.RepoPool) (k : task_key.TaskKey) (i : Usize)
    {x} (hx : pool_queries.remove_from_all_local_deques_loop p k i = ok x) : CoreEq p (poolOf x) := by
  unfold pool_queries.remove_from_all_local_deques_loop at hx
  dsimp only at hx
  split at hx
  · pmut hx
    pstep hx as ld hld
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have ih := remove_from_all_local_deques_loop_core _ k i2 hx
    refine CoreEq.trans ?_ ih
    exact ⟨rfl, slotsCore_set (fun _ => rfl), rfl⟩
  · simp only [ok_eq_ok_iff] at hx
    subst hx
    exact CoreEq.refl _
termination_by p.slots.val.length - i.val
decreasing_by simp_all [alloc.vec.Vec.set_val_eq]; scalar_tac

theorem remove_from_all_local_deques_core (p : repo_pool.RepoPool) (k : task_key.TaskKey) {p'}
    (hx : pool_queries.remove_from_all_local_deques p k = ok p') : CoreEq p p' := by
  unfold pool_queries.remove_from_all_local_deques at hx
  pstep hx as ⟨rk, mw, v, gpq, v1, b⟩ hl
  simp only [ok_eq_ok_iff] at hx
  subst hx
  exact remove_from_all_local_deques_loop_core p k 0#usize hl

theorem promote_local_recovery_to_global_core (p : repo_pool.RepoPool) (i : Usize) {p'}
    (hx : pool_queries.promote_local_recovery_to_global p i = ok p') : CoreEq p p' := by
  unfold pool_queries.promote_local_recovery_to_global at hx
  pstep hx as t ht
  pstep hx as pt hpt
  pstep hx as b hb
  split at hx
  · simp only [ok_eq_ok_iff] at hx; subst hx; exact CoreEq.refl _
  · pstep hx as b1 hb1
    split at hx
    · pstep hx as p1 hp1
      have hc := remove_from_all_local_deques_core p t.key hp1
      pstep hx as t1 ht1
      pstep hx as b2 hb2
      split at hx
      · pstep hx as g hg
        simp only [ok_eq_ok_iff] at hx; subst hx
        exact ⟨hc.tasks, hc.slots, hc.mw⟩
      · simp only [ok_eq_ok_iff] at hx; subst hx; exact hc
    · simp only [ok_eq_ok_iff] at hx; subst hx; exact CoreEq.refl _

theorem wf_exclude_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {k : task_key.TaskKey}
    {b : Bool} {r} (h : WellFormed p e) (hx : task_ops.exclude_task p k b = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.exclude_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    dsimp only at hx
    pstep hx as v hv
    have hc : tasksCore { p with tasks := v } = tasksCore p := by
      split at hv <;>
      · pmut hv
        simp only [ok_eq_ok_iff] at hv; subst hv
        exact tasksCore_set (fun _ => rfl)
    pfinish hx
    rw [← hx.2]
    exact wellFormed_congr hc rfl rfl h

theorem wf_unexclude_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {k : task_key.TaskKey}
    {b : Bool} {r} (h : WellFormed p e) (hx : task_ops.unexclude_task p k b = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.unexclude_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    dsimp only at hx
    pstep hx as v hv
    have hc : tasksCore { p with tasks := v } = tasksCore p := by
      split at hv <;>
      · pmut hv
        simp only [ok_eq_ok_iff] at hv; subst hv
        exact tasksCore_set (fun _ => rfl)
    pfinish hx
    rw [← hx.2]
    exact wellFormed_congr hc rfl rfl h

theorem wf_reprioritize_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {k : task_key.TaskKey}
    {pri : priority_tier.PriorityTier} {r} (h : WellFormed p e)
    (hx : task_ops.reprioritize_task p k pri = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.reprioritize_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    dsimp only at hx
    pmut hx
    pstep hx as t1 ht1
    pstep hx as ef hef
    pstep hx as p1 hp1
    have hc := promote_local_recovery_to_global_core _ idx hp1
    pfinish hx
    rw [← hx.2]
    exact (CoreEq.trans ⟨tasksCore_set (fun _ => rfl), rfl, rfl⟩ hc).wf h

theorem requeue_runnable_task_core (p : repo_pool.RepoPool) (i : Usize) {p'}
    (hx : pool_queries.requeue_runnable_task p i = ok p') : CoreEq p p' := by
  unfold pool_queries.requeue_runnable_task at hx
  pidx hx as hi
  pstep hx as pt hpt
  pstep hx as b hb
  split at hx
  · pstep hx as p1 hp1
    have hc := remove_from_all_local_deques_core p _ hp1
    pstep hx as g hg
    simp only [ok_eq_ok_iff] at hx; subst hx
    exact ⟨hc.tasks, hc.slots, hc.mw⟩
  · pstep hx as b1 hb1
    split at hx
    · simp only [ok_eq_ok_iff] at hx; subst hx; exact CoreEq.refl _
    · pstep hx as p1 hp1
      have hc := remove_from_all_local_deques_core p _ hp1
      pstep hx as g hg
      simp only [ok_eq_ok_iff] at hx; subst hx
      exact ⟨hc.tasks, hc.slots, hc.mw⟩

end WorkstealDomainProofs

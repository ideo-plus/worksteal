import WorkstealDomainProofs.Preservation.TaskOps
import WorkstealDomainProofs.Spec.PrConflict

/-! ループを含む遷移（一時停止・滞留 PR 昇格・Cooldown 解除）と、PR 紐付け・リース延長の保存。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 一時停止の切り替えは Busy と Draining を入れ替えるだけで、スロットの核を変えない。 -/
theorem set_pool_paused_loop_core (v : alloc.vec.Vec worker_slot.WorkerSlot) (paused : Bool) (i : Usize) {v'}
    (hx : task_ops.set_pool_paused_loop v paused i = ok v') : v'.val.map slotCore = v.val.map slotCore := by
  unfold task_ops.set_pool_paused_loop at hx
  dsimp only at hx
  split at hx
  · pstep hx as v1 hv1
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have hc : v1.val.map slotCore = v.val.map slotCore ∧ v1.val.length = v.val.length := by
      repeat' (first
        | (simp only [ok_eq_ok_iff] at hv1; subst hv1; exact ⟨rfl, rfl⟩)
        | (pmut hv1; simp only [ok_eq_ok_iff] at hv1; subst hv1
           refine ⟨?_, by simp [alloc.vec.Vec.set_val_eq]⟩
           rw [alloc.vec.Vec.set_val_eq]
           exact map_set_of_eq _ _ _ _ (fun _ => by simp_all [slotCore, isLeased]))
        | (split at hv1)
        | (pidx hv1 as hi)
        | (pstep hv1 as b hb; rw [slotState_eq_eq, ok_eq_ok_iff] at hb; subst hb))
    rw [set_pool_paused_loop_core v1 paused i2 hx, hc.1]
  · simp only [ok_eq_ok_iff] at hx; subst hx; rfl
termination_by v.val.length - i.val
decreasing_by have := hc.2; scalar_tac

theorem wf_set_pool_paused {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {paused : Bool} {o}
    (h : WellFormed p e) (hx : task_ops.set_pool_paused p paused = ok (o, p')) : WellFormed p' e := by
  unfold task_ops.set_pool_paused at hx
  pstep hx as v hv
  pfinish hx
  obtain ⟨-, rfl⟩ := hx
  exact wellFormed_congr (p := p) rfl (by simp only [slotsCore]; exact set_pool_paused_loop_core _ _ _ hv) rfl h

theorem wf_pause_repo {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {o}
    (h : WellFormed p e) (hx : task_ops.pause_repo p = ok (o, p')) : WellFormed p' e :=
  wf_set_pool_paused h (by simpa [task_ops.pause_repo] using hx)

theorem wf_resume_repo {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {o}
    (h : WellFormed p e) (hx : task_ops.resume_repo p = ok (o, p')) : WellFormed p' e :=
  wf_set_pool_paused h (by simpa [task_ops.resume_repo] using hx)

/-- 滞留 PR の昇格は優先度だけを変え、核を変えない。 -/
theorem promote_stale_prs_loop_core (p : repo_pool.RepoPool) (thr now out) (i : Usize) {rk mw sl gq ts pa o}
    (hx : task_ops.promote_stale_prs_loop p thr now out i = ok (rk, mw, sl, gq, ts, pa, o)) :
    CoreEq p { repo_key := rk, max_workers := mw, slots := sl, global_queue := gq, tasks := ts, paused := pa } := by
  unfold task_ops.promote_stale_prs_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    pstep hx as ⟨v, o1⟩ hv
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have hc : tasksCore { p with tasks := v } = tasksCore p ∧ v.val.length = p.tasks.val.length := by
      repeat' (first
        | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv; obtain ⟨rfl, -⟩ := hv; exact ⟨rfl, rfl⟩)
        | (split at hv)
        | (pmut hv; pidx hv as hi'; pfinish hv; obtain ⟨rfl, -⟩ := hv
           exact ⟨tasksCore_set (fun _ => rfl), by simp [alloc.vec.Vec.set_val_eq]⟩)
        | (pstep hv as x hx'))
    have ih := promote_stale_prs_loop_core _ thr now o1 i2 hx
    exact CoreEq.trans ⟨hc.1, rfl, rfl⟩ ih
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl, rfl, rfl, rfl, rfl, -⟩ := hx
    exact CoreEq.refl _
termination_by p.tasks.val.length - i.val
decreasing_by have := hc.2; scalar_tac

theorem wf_promote_stale_prs {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {thr now o}
    (h : WellFormed p e) (hx : task_ops.promote_stale_prs p thr now = ok (o, p')) : WellFormed p' e := by
  unfold task_ops.promote_stale_prs at hx
  pstep hx as out hout
  pstep hx as ⟨rk, mw, sl, gq, ts, pa, o1⟩ hl
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  exact (promote_stale_prs_loop_core p thr now out 0#usize hl).wf h

/-- Cooldown 解除は `Cooldown` のタスクを `Queued` / `Blocked` へ弱める（ループ不変条件は `WellFormed` そのもの）。 -/
theorem wf_tick_cooldown_loop (p : repo_pool.RepoPool) (now out) (i : Usize) {e : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) {rk mw sl gq ts pa o}
    (hx : task_ops.tick_cooldown_loop p now out i = ok (rk, mw, sl, gq, ts, pa, o)) :
    WellFormed { repo_key := rk, max_workers := mw, slots := sl, global_queue := gq, tasks := ts, paused := pa } e := by
  unfold task_ops.tick_cooldown_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    pstep hx as ⟨gpq, v, o1⟩ hgv
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have hwf : WellFormed { p with global_queue := gpq, tasks := v } e ∧ v.val.length = p.tasks.val.length := by
      rw [taskState_eq_eq, ok_eq_ok_iff] at hb; subst hb
      split at hgv
      · rename_i hc
        pstep hgv as rd hrd
        split at hgv
        · pstep hgv as b1 hb1
          pstep hgv as ns hns
          pmut hgv; pmut hgv
          pstep hgv as b2 hb2
          pstep hgv as ⟨g1, v2⟩ hg1
          pstep hgv as o2 ho2
          simp only [ok_eq_ok_iff, Prod.mk.injEq] at hgv
          obtain ⟨rfl, rfl, -⟩ := hgv
          split at hns <;> simp only [ok_eq_ok_iff] at hns <;> subst hns <;> split at hg1 <;>
            (try pstep hg1 as g hg) <;> simp only [ok_eq_ok_iff, Prod.mk.injEq] at hg1 <;>
            obtain ⟨rfl, rfl⟩ := hg1 <;> refine ⟨?_, by simp [alloc.vec.Vec.set_val_eq]⟩ <;> wf_weak_close h hi
        · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hgv; obtain ⟨rfl, rfl, -⟩ := hgv; exact ⟨h, rfl⟩
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hgv; obtain ⟨rfl, rfl, -⟩ := hgv; exact ⟨h, rfl⟩
    exact wf_tick_cooldown_loop _ now o1 i2 hwf.1 hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl, rfl, rfl, rfl, rfl, -⟩ := hx
    exact h
termination_by p.tasks.val.length - i.val
decreasing_by have := hwf.2; scalar_tac

theorem wf_tick_cooldown {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {now o}
    (h : WellFormed p e) (hx : task_ops.tick_cooldown p now = ok (o, p')) : WellFormed p' e := by
  unfold task_ops.tick_cooldown at hx
  pstep hx as out hout
  pstep hx as ⟨rk, mw, sl, gq, ts, pa, o1⟩ hl
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  exact wf_tick_cooldown_loop p now out 0#usize h hl

/-- リース延長は活動時刻と猶予期限だけを変え、核を変えない。 -/
theorem wf_verify_fencing_and_update_status {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k ep now r} (h : WellFormed p e) (hx : fencing.verify_fencing_and_update_status p k ep now = ok (r, p')) :
    WellFormed p' e := by
  unfold fencing.verify_fencing_and_update_status at hx
  pstep hx as r0 hr0
  pstep hx as cf hcf
  split at hx
  · pstep hx as o ho
    cases o with
    | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
    | some idx =>
      simp only at hx
      pidx hx as hi
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
      · rename_i l hl
        pstep hx as b hb
        pstep hx as ts hts
        pmut hx
        pfinish hx
        obtain ⟨-, rfl⟩ := hx
        exact wellFormed_congr (tasksCore_set (fun _ => by simp [taskCore, hl, leaseCore])) rfl rfl h
  · pfinish hx
    obtain ⟨-, rfl⟩ := hx
    exact h

/-- `prConflictFrom` が偽なら、無視位置以外のアクティブなタスクはその PR を持たない。 -/
theorem prConflictFrom_false (pr : pr_number.PrNumber) (ign : Option Nat) (l : List task.Task) (s : Nat)
    (hf : prConflictFrom pr ign l s = false) (d : Nat) (hd : d < l.length) (hign : ign ≠ some (s + d))
    (hact : isActive l[d].state = true) : l[d].pr_number ≠ some pr := by
  intro hpr
  have := prConflictFrom_of_mem pr ign l s d l[d] (List.getElem?_eq_getElem hd) hign hact hpr
  rw [hf] at this
  exact absurd this (by decide)

/-- PR だけを変える 1 件更新の後も、他のアクティブなタスクがその PR を持たなければ `WellFormed` が成り立つ。 -/
theorem wf_set_pr {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Usize}
    (hi : i.val < p.tasks.val.length) {pr : pr_number.PrNumber} {y : task.Task}
    (hy : taskCore y = ⟨p.tasks.val[i.val].key, issuesN p.tasks.val[i.val].linked_issues,
      issuesN p.tasks.val[i.val].blocked_by_issues, p.tasks.val[i.val].state, some pr,
      p.tasks.val[i.val].active_lease.map leaseCore⟩)
    (hconf : ∀ k (hk : k < p.tasks.val.length), k ≠ i.val → isActive p.tasks.val[k].state = true →
      p.tasks.val[k].pr_number ≠ some pr) {g : global_priority_queue.GlobalPriorityQueue} :
    WellFormed { p with global_queue := g, tasks := p.tasks.set i y } e := by
  rw [wellFormed_iff_core] at h ⊢
  have e1 : tasksCore { p with global_queue := g, tasks := p.tasks.set i y } =
      (tasksCore p).set i.val (taskCore y) := by
    simp [tasksCore, alloc.vec.Vec.set_val_eq, List.map_set]
  rw [e1, hy]
  have hc' : ∀ k (hk : k < (tasksCore p).length), k ≠ i.val → isActive (tasksCore p)[k].state = true →
      (tasksCore p)[k].pr ≠ some pr := by
    intro k hk hki ha
    simp only [tasksCore, List.getElem_map, taskCore] at ha ⊢
    exact hconf k (by simpa [tasksCore] using hk) hki ha
  have := wfcore_set_pr h (by simpa [tasksCore] using hi) hc'
  simpa [tasksCore, taskCore, slotsCore] using this

theorem wf_link_pr_to_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {k : task_key.TaskKey}
    {pr : pr_number.PrNumber} {r} (h : WellFormed p e) (hx : task_ops.link_pr_to_task p k pr = ok (r, p')) :
    WellFormed p' e := by
  unfold task_ops.link_pr_to_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    simp only at hx
    pstep hx as b hb
    have hb' := spec_of_eq_ok (has_active_pr_conflict_spec p pr (some idx)) hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
    · rename_i hbf
      pidx hx as hi
      pstep hx as b1 hb1
      split at hx
      · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact h
      · pstep hx as b2 hb2
        split at hx
        · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
        · pmut hx; pmut hx; pmut hx; pmut hx; pmut hx; pmut hx
          pfinish hx
          obtain ⟨-, rfl⟩ := hx
          refine wf_set_pr h hi (pr := pr) (by simp [taskCore]) ?_
          intro kk hk hki ha
          have hf : prConflictFrom pr (some idx.val) p.tasks.val 0 = false := by
            simp only [Option.map_some] at hb'
            rw [← hb']; simpa using hbf
          exact prConflictFrom_false pr _ _ 0 hf kk hk (by simpa using fun h' => hki h'.symm) ha

end WorkstealDomainProofs

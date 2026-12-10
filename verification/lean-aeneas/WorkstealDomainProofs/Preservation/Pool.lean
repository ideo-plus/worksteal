import WorkstealDomainProofs.Preservation.TaskOps

/-! スロット側の遷移（ワーカー登録・故障復帰・ローカル deque 投入）の保存。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem register_worker_loop_ok (v : alloc.vec.Vec worker_slot.WorkerSlot) (w : worker_key.WorkerKey) (i : Usize)
    {r v'} (hx : repo_pool.RepoPool.register_worker_loop v w i = ok (r, v')) :
    v' = v ∨ ((∀ k (hk : k < v.val.length), i.val ≤ k → v.val[k].worker_key ≠ w) ∧
      ∃ ld, v'.val = v.val ++ [⟨w, .Idle, none, ld⟩]) := by
  unfold repo_pool.RepoPool.register_worker_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    rw [workerKey_eq_eq, ok_eq_ok_iff] at hb
    subst hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      left; exact hx.2.symm
    · rename_i hne
      pstep hx as i2 hi2
      have hi2' := uadd_eq_ok hi2
      rcases register_worker_loop_ok v w i2 hx with h | ⟨hall, rest⟩
      · exact Or.inl h
      · refine Or.inr ⟨fun k hk hik => ?_, rest⟩
        by_cases hki : k = i.val
        · subst hki; simpa using hne
        · exact hall k hk (by scalar_tac)
  · rename_i hge
    pstep hx as ws hws
    pstep hx as v1 hv1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    unfold worker_slot.WorkerSlot.new at hws
    pstep hws as ld hld
    simp only [ok_eq_ok_iff] at hws
    subst hws
    refine Or.inr ⟨fun k hk hik => absurd hk (by scalar_tac), ld, vec_push_eq_ok hv1⟩
termination_by v.val.length - i.val
decreasing_by scalar_tac

theorem wf_register_worker {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {w : worker_key.WorkerKey}
    {r} (h : WellFormed p e) (hx : repo_pool.RepoPool.register_worker p w = ok (r, p')) : WellFormed p' e := by
  unfold repo_pool.RepoPool.register_worker at hx
  dsimp only at hx
  pstep hx as cap hcap
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  · rename_i hlt
    pstep hx as ⟨r0, v⟩ hl
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    have hcap' : cap.val = p.max_workers.val := by
      unfold max_workers.MaxWorkers.as_usize at hcap
      simp only [ok_eq_ok_iff] at hcap
      subst hcap
      simp
    rcases register_worker_loop_ok p.slots w 0#usize hl with rfl | ⟨hall, ld, hv⟩
    · exact h
    · rw [wellFormed_iff_core] at h ⊢
      have e1 : slotsCore { p with slots := v } = slotsCore p ++ [⟨w, false, none⟩] := by
        simp [slotsCore, hv, slotCore, isLeased]
      rw [e1]
      refine wfcore_push_slot h w ?_ ?_
      · intro s hs
        obtain ⟨k, hk, rfl⟩ := List.mem_iff_getElem.mp hs
        simpa [slotsCore, slotCore] using hall k (by simpa [slotsCore] using hk) (by simp)
      · simp only [slotsCore, List.length_map]
        have : ¬ (p.slots.len ≥ cap) := hlt
        scalar_tac

/-- 故障スロットは `WellFormed` の下で担当タスクを持たない。 -/
theorem cur_none_of_not_leased {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e)
    {s : worker_slot.WorkerSlot} (hs : s ∈ p.slots.val) (hl : isLeased s.state = false) : s.current_task = none := by
  cases hc : s.current_task with
  | none => rfl
  | some k =>
    have := (h.slot_to_lease s hs k hc).1
    rw [hl] at this; exact absurd this (by decide)

theorem recover_faulted_worker_loop_wf (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (i : Usize)
    {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {r rk mw sl gq ts pa}
    (hx : repo_pool.RepoPool.recover_faulted_worker_loop p w i = ok (r, rk, mw, sl, gq, ts, pa)) :
    WellFormed { repo_key := rk, max_workers := mw, slots := sl, global_queue := gq, tasks := ts, paused := pa } e := by
  unfold repo_pool.RepoPool.recover_faulted_worker_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    split at hx
    · pstep hx as b1 hb1
      rw [slotState_ne_eq, ok_eq_ok_iff] at hb1
      subst hb1
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, rfl, rfl, rfl, rfl, rfl⟩ := hx
        exact h
      · rename_i hf
        simp only [decide_eq_true_eq, not_not] at hf
        pmut hx; pmut hx
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, rfl, rfl, rfl, rfl, rfl⟩ := hx
        have hcur := cur_none_of_not_leased h (List.getElem_mem hi) (by rw [hf]; rfl)
        refine wellFormed_congr (p := p) rfl ?_ rfl h
        simp only [slotsCore, alloc.vec.Vec.set_val_eq]
        exact map_set_of_eq _ _ _ _ (fun _ => by simp [slotCore, hf, hcur, isLeased])
    · pstep hx as i2 hi2
      have hi2' := uadd_eq_ok hi2
      exact recover_faulted_worker_loop_wf p w i2 h hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, rfl, rfl, rfl, rfl, rfl⟩ := hx
    exact h
termination_by p.slots.val.length - i.val
decreasing_by scalar_tac

theorem wf_recover_faulted_worker {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {w : worker_key.WorkerKey} {r} (h : WellFormed p e)
    (hx : repo_pool.RepoPool.recover_faulted_worker p w = ok (r, p')) : WellFormed p' e := by
  unfold repo_pool.RepoPool.recover_faulted_worker at hx
  pstep hx as ⟨r0, rk, mw, sl, gq, ts, pa⟩ hl
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  exact recover_faulted_worker_loop_wf p w 0#usize h hl

theorem enqueue_local_task_loop0_eq (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (si : Option Usize)
    (s : Usize) {rk mw sl gq ts pa si'}
    (hx : repo_pool.RepoPool.enqueue_local_task_loop0 p w si s = ok (rk, mw, sl, gq, ts, pa, si')) :
    rk = p.repo_key ∧ mw = p.max_workers ∧ sl = p.slots ∧ gq = p.global_queue ∧ ts = p.tasks ∧ pa = p.paused := by
  unfold repo_pool.RepoPool.enqueue_local_task_loop0 at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    pstep hx as si1 hsi1
    pstep hx as s1 hs1
    have hs1' := uadd_eq_ok hs1
    exact enqueue_local_task_loop0_eq p w si1 s1 hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl, rfl, rfl, rfl, rfl, -⟩ := hx
    exact ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
termination_by p.slots.val.length - s.val
decreasing_by scalar_tac

theorem wf_enqueue_local_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {w : worker_key.WorkerKey} {k : task_key.TaskKey} {r} (h : WellFormed p e)
    (hx : repo_pool.RepoPool.enqueue_local_task p w k = ok (r, p')) : WellFormed p' e := by
  unfold repo_pool.RepoPool.enqueue_local_task at hx
  pstep hx as ⟨rk, mw, sl, gq, ts, pa, si⟩ hl
  obtain ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩ := enqueue_local_task_loop0_eq p w none 0#usize hl
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx
       first
         | exact h
         | exact wellFormed_congr (p := p) rfl (slotsCore_set (fun _ => rfl)) rfl h)
    | (split at hx)
    | (pmut hx)
    | (pstep hx as x hx'))

end WorkstealDomainProofs

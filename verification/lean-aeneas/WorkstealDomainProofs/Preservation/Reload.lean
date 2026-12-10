import WorkstealDomainProofs.Preservation.Pool
import WorkstealDomainProofs.Theorems.WorkerCap

/-! `max_workers` 再読込（スロットの縮小）の保存。

縮小時のスロット列は「稼働スロット全部」の後ろに「非稼働スロットの先頭から上限までの分」を並べたもので、
元のスロット列の部分列の置換になる（ワーカーの重複なし・稼働スロットの保持・上限内）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem duplicate_worker_slot_loop_eq (s : worker_slot.WorkerSlot) (ents : alloc.vec.Vec task_key.TaskKey) (i : Usize)
    {wk st cur ents'} (hx : decision.duplicate_worker_slot_loop s ents i = ok (wk, st, cur, ents')) :
    wk = s.worker_key ∧ st = s.state ∧ cur = s.current_task := by
  unfold decision.duplicate_worker_slot_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hk
    pstep hx as e1 he1
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    exact duplicate_worker_slot_loop_eq s e1 i2 hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, rfl, rfl, -⟩ := hx
    exact ⟨rfl, rfl, rfl⟩
termination_by s.local_deque.entries.val.length - i.val
decreasing_by scalar_tac

theorem duplicate_worker_slot_core {s s' : worker_slot.WorkerSlot}
    (hx : decision.duplicate_worker_slot s = ok s') : slotCore s' = slotCore s := by
  unfold decision.duplicate_worker_slot at hx
  pstep hx as ⟨wk, st, cur, ents⟩ hl
  simp only [ok_eq_ok_iff] at hx
  subst hx
  obtain ⟨rfl, rfl, rfl⟩ := duplicate_worker_slot_loop_eq s _ 0#usize hl
  rfl

/-- 稼働スロットの収集。 -/
theorem reload_loop0_core (v kept : alloc.vec.Vec worker_slot.WorkerSlot) (i : Usize) {kept'}
    (hx : decision.apply_max_workers_reload_loop0 v kept i = ok kept') :
    kept'.val.map slotCore = kept.val.map slotCore ++ ((v.val.map slotCore).drop i.val).filter (·.leased) := by
  unfold decision.apply_max_workers_reload_loop0 at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    pidx hx as hi
    pstep hx as busy hbusy
    pstep hx as k1 hk1
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    rw [reload_loop0_core v k1 i2 hx]
    have hdrop : (v.val.map slotCore).drop i.val = slotCore v.val[i.val] :: (v.val.map slotCore).drop (i.val + 1) := by
      rw [List.drop_eq_getElem_cons (by simpa using hi)]; simp
    rw [hdrop, hi2']
    have hb : busy = isLeased v.val[i.val].state := by
      cases hs : v.val[i.val].state <;> simp [hs] at hbusy <;> simp [← hbusy, isLeased]
    split at hk1
    · rename_i hbt
      pstep hk1 as s1 hs1
      have hc := duplicate_worker_slot_core hs1
      rw [vec_push_eq_ok hk1]
      have hl : (slotCore v.val[i.val]).leased = true := by simp [slotCore, ← hb, hbt]
      simp [hl, hc]
    · rename_i hbf
      simp only [ok_eq_ok_iff] at hk1
      subst hk1
      have hl : (slotCore v.val[i.val]).leased = false := by simp [slotCore, ← hb]; simpa using hbf
      simp [hl]
  · rename_i hge
    simp only [ok_eq_ok_iff] at hx
    subst hx
    have : (v.val.map slotCore).drop i.val = [] := List.drop_eq_nil_of_le (by simp; scalar_tac)
    simp [this]
termination_by v.val.length - i.val
decreasing_by scalar_tac

/-- 非稼働スロットを上限まで追加し、残りの deque をグローバルキューへ移す。 -/
theorem reload_loop1_core (v : alloc.vec.Vec worker_slot.WorkerSlot) (g : global_priority_queue.GlobalPriorityQueue)
    (limit : Usize) (kept : alloc.vec.Vec worker_slot.WorkerSlot) (j : Usize) {g' kept'}
    (hx : decision.apply_max_workers_reload_loop1 v g limit kept j = ok (g', kept')) :
    kept'.val.map slotCore = kept.val.map slotCore ++
      (((v.val.map slotCore).drop j.val).filter (fun s => !s.leased)).take (limit.val - kept.val.length) := by
  unfold decision.apply_max_workers_reload_loop1 at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    pidx hx as hi
    have hdrop : (v.val.map slotCore).drop j.val = slotCore v.val[j.val] :: (v.val.map slotCore).drop (j.val + 1) := by
      rw [List.drop_eq_getElem_cons (by simpa using hi)]; simp
    pstep hx as busy hbusy
    have hb : busy = isLeased v.val[j.val].state := by
      cases hs : v.val[j.val].state <;> simp [hs] at hbusy <;> simp [← hbusy, isLeased]
    split at hx
    · rename_i hbt
      pstep hx as j1 hj1
      have hj1' := uadd_eq_ok hj1
      rw [reload_loop1_core v g limit kept j1 hx, hdrop, hj1']
      have hl : (slotCore v.val[j.val]).leased = true := by simp [slotCore, ← hb, hbt]
      simp [hl]
    · rename_i hbf
      have hl : (slotCore v.val[j.val]).leased = false := by simp [slotCore, ← hb]; simpa using hbf
      split at hx
      · rename_i hklt
        pstep hx as s1 hs1
        pstep hx as k1 hk1
        pstep hx as j1 hj1
        have hj1' := uadd_eq_ok hj1
        have hc := duplicate_worker_slot_core hs1
        have hk1v := vec_push_eq_ok hk1
        rw [reload_loop1_core v g limit k1 j1 hx, hdrop, hj1', hk1v]
        have hklt' : kept.val.length < limit.val := by scalar_tac
        have : limit.val - kept.val.length = (limit.val - (kept.val.length + 1)) + 1 := by omega
        simp [hl, hc, this, List.take_succ_cons]
      · rename_i hkge
        pmut hx
        pstep hx as ⟨dr, ld⟩ hdr
        pstep hx as g1 hg1
        pstep hx as j1 hj1
        have hj1' := uadd_eq_ok hj1
        have ih := reload_loop1_core _ g1 limit kept j1 hx
        have hkge' : limit.val ≤ kept.val.length := by scalar_tac
        have h0 : limit.val - kept.val.length = 0 := by omega
        rw [h0] at ih ⊢
        simpa using ih
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    have : (v.val.map slotCore).drop j.val = [] := List.drop_eq_nil_of_le (by simp; scalar_tac)
    simp [this]
termination_by v.val.length - j.val
decreasing_by all_goals (simp_all [alloc.vec.Vec.set_val_eq]; scalar_tac)

theorem wf_apply_max_workers_reload {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {m : max_workers.MaxWorkers} {r} (h : WellFormed p e)
    (hx : decision.apply_max_workers_reload p m = ok (r, p')) : WellFormed p' e := by
  unfold decision.apply_max_workers_reload at hx
  pstep hx as r0 hr0
  pstep hx as cf hcf
  cases cf with
  | Break res =>
    simp only at hx
    pfinish hx
    obtain ⟨-, rfl⟩ := hx
    exact h
  | Continue u =>
    simp only at hx
    -- 縮小の検査を通過したので、稼働数は新しい上限以下
    have hbusy : busyN p ≤ m.val := by
      unfold decision.validate_max_workers_reload at hr0
      pstep hr0 as lim hlim
      pstep hr0 as n hn
      have hn' := spec_of_eq_ok (busy_count_spec p) hn
      unfold max_workers.MaxWorkers.as_usize at hlim
      simp only [ok_eq_ok_iff] at hlim
      subst hlim
      split at hr0
      · simp only [ok_eq_ok_iff] at hr0
        subst hr0
        simp [core.result.Result.Insts.CoreOpsTry.branch] at hcf
      · rename_i hge
        have : ¬ (UScalar.cast UScalarTy.Usize m).val < n.val := by simpa [UScalar.lt_equiv] using hge
        simp only [U16.cast_Usize_val_eq] at this
        omega
    pstep hx as lim hlim
    have hlimv : lim.val = m.val := by
      unfold max_workers.MaxWorkers.as_usize at hlim
      simp only [ok_eq_ok_iff] at hlim
      subst hlim
      simp
    rw [wellFormed_iff_core] at h ⊢
    split at hx
    · rename_i hgt
      pstep hx as k0 hk0
      pstep hx as ⟨g1, k1⟩ hk1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl⟩ := hx
      have e0 := reload_loop0_core p.slots _ 0#usize hk0
      have e1 := reload_loop1_core p.slots p.global_queue lim k0 0#usize hk1
      set B := (p.slots.val.map slotCore).filter (·.leased) with hB
      set I := (p.slots.val.map slotCore).filter (fun s => !s.leased) with hI
      have e0' : k0.val.map slotCore = B := by rw [e0]; simp [hB]
      have hk0len : k0.val.length = B.length := by
        have := congrArg List.length e0'; simpa using this
      have hfinal : slotsCore { p with max_workers := m, slots := k1, global_queue := g1 } =
          B ++ I.take (lim.val - B.length) := by
        simp only [slotsCore]; rw [e1, e0', hk0len]; simp [hI]
      rw [hfinal]
      have hBlen : B.length = busyN p := by
        simp [hB, busyN, List.countP_eq_length_filter, List.filter_map, Function.comp_def, slotCore]
      refine wfcore_reslot h ?_ ?_ ?_ ?_
      · intro s hs
        rcases List.mem_append.mp hs with hs | hs
        · exact List.mem_of_mem_filter hs
        · exact List.mem_of_mem_filter (List.mem_of_mem_take hs)
      · have hperm : List.Perm (B ++ I) (slotsCore p) := by
          simpa [hB, hI, slotsCore] using List.filter_append_perm (·.leased) (p.slots.val.map slotCore)
        have hsub : List.Sublist (B ++ I.take (lim.val - B.length)) (B ++ I) :=
          (List.take_sublist _ _).append_left B
        have hnd : ((B ++ I).map (·.wk)).Nodup := (hperm.map _).nodup_iff.mpr h.worker_keys_nodup
        exact hnd.sublist (hsub.map _)
      · intro s hs hl
        exact List.mem_append_left _ (List.mem_filter.mpr ⟨hs, hl⟩)
      · simp only [List.length_append, List.length_take]
        rw [hBlen] at ⊢
        have := hbusy
        omega
    · rename_i hle
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl⟩ := hx
      refine wfcore_reslot h (fun s hs => hs) h.worker_keys_nodup (fun s hs _ => hs) ?_
      simp only [slotsCore, List.length_map]
      have : ¬ p.slots.len > lim := hle
      scalar_tac

end WorkstealDomainProofs

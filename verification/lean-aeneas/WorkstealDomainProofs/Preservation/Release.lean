import WorkstealDomainProofs.Preservation.Pool

/-! リースを解放する遷移（完了報告・Merge Queue 投入・マージ）の保存。

キューや deque の副作用を含むため、遷移後のプールの核を「元の核を位置更新したもの」として計算し、
核の上の更新補題（`wfcore_release` / `wfcore_set_weak`）で閉じる。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 核の上で弱い 1 件更新になっていれば `WellFormed` が移る。 -/
theorem wf_weak_core {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Nat}
    (hi : i < p.tasks.val.length) {y : task.Task} (hw : TWeak (taskCore p.tasks.val[i]) (taskCore y))
    (ht : tasksCore p' = (tasksCore p).set i (taskCore y)) (hs : slotsCore p' = slotsCore p)
    (hm : p'.max_workers = p.max_workers) : WellFormed p' e := by
  rw [wellFormed_iff_core] at h ⊢
  rw [ht, hs, hm]
  exact wfcore_set_weak h (by simpa [tasksCore] using hi) (by simpa [tasksCore] using hw)

/-- 核の上でリース解放になっていれば `WellFormed` が移る。 -/
theorem wf_release_core {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Nat}
    (hi : i < p.tasks.val.length) {l : lease.Lease} (hl : p.tasks.val[i].active_lease = some l) {j : Nat}
    (hj : j < p.slots.val.length) (hsj : p.slots.val[j].worker_key = l.worker_key) {y : task.Task}
    (hyk : y.key = p.tasks.val[i].key) (hyl : y.linked_issues = p.tasks.val[i].linked_issues)
    (hyb : y.blocked_by_issues = p.tasks.val[i].blocked_by_issues) (hyp : y.pr_number = p.tasks.val[i].pr_number)
    (hyn : y.active_lease = none) (hys : y.state ≠ .Assigned)
    (hya : isActive y.state = true → isActive p.tasks.val[i].state = true)
    (ht : tasksCore p' = (tasksCore p).set i (taskCore y))
    (hs : slotsCore p' = (slotsCore p).set j ⟨p.slots.val[j].worker_key, false, none⟩)
    (hm : p'.max_workers = p.max_workers) : WellFormed p' e := by
  rw [wellFormed_iff_core] at h ⊢
  rw [ht, hs, hm]
  have hi' : i < (tasksCore p).length := by simpa [tasksCore] using hi
  have hj' : j < (slotsCore p).length := by simpa [slotsCore] using hj
  have hti : (tasksCore p)[i] = taskCore p.tasks.val[i] := by simp [tasksCore]
  have hsj' : (slotsCore p)[j] = slotCore p.slots.val[j] := by simp [slotsCore]
  have hs' : (⟨p.slots.val[j].worker_key, false, none⟩ : SCore) = ⟨((slotsCore p)[j]).wk, false, none⟩ := by
    rw [hsj']; rfl
  rw [hs']
  refine wfcore_release h hi' hj' (l := leaseCore l) ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_
  · rw [hti]; simp [taskCore, hl]
  · rw [hsj']; simp [slotCore, leaseCore, hsj]
  · rw [hti]; simp [taskCore, hyk]
  · rw [hti]; simp [taskCore, hyl]
  · rw [hti]; simp [taskCore, hyb]
  · rw [hti]; simp [taskCore, hyp]
  · simp [taskCore, hyn]
  · simpa [taskCore] using hys
  · rw [hti]; simpa [taskCore] using hya

theorem find_slot_index_loop_ok (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (i : Usize) {o}
    (hx : pool_queries.find_slot_index_loop p w i = ok o) :
    (∀ j, o = some j → ∃ hj : j.val < p.slots.val.length, p.slots.val[j.val].worker_key = w) ∧
    (o = none → ∀ k (hk : k < p.slots.val.length), i.val ≤ k → p.slots.val[k].worker_key ≠ w) := by
  unfold pool_queries.find_slot_index_loop at hx
  dsimp only at hx
  split at hx
  · pidx hx as hi
    pstep hx as b hb
    rw [workerKey_eq_eq, ok_eq_ok_iff] at hb
    subst hb
    split at hx
    · rename_i heq
      simp only [ok_eq_ok_iff] at hx
      subst hx
      refine ⟨fun j hj => ?_, fun hn => by simp at hn⟩
      simp only [Option.some.injEq] at hj
      subst hj
      exact ⟨hi, by simpa using heq⟩
    · rename_i hne
      pstep hx as i2 hi2
      have hi2' := uadd_eq_ok hi2
      obtain ⟨h1, h2⟩ := find_slot_index_loop_ok p w i2 hx
      refine ⟨h1, fun hn k hk hik => ?_⟩
      by_cases hki : k = i.val
      · subst hki; simpa using hne
      · exact h2 hn k hk (by scalar_tac)
  · rename_i hge
    simp only [ok_eq_ok_iff] at hx
    subst hx
    refine ⟨fun j hj => by simp at hj, fun _ k hk hik => absurd hk (by scalar_tac)⟩
termination_by p.slots.val.length - i.val
decreasing_by scalar_tac

theorem find_slot_index_ok (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) {o}
    (hx : pool_queries.find_slot_index p w = ok o) :
    (∀ j, o = some j → ∃ hj : j.val < p.slots.val.length, p.slots.val[j.val].worker_key = w) ∧
    (o = none → ∀ s ∈ p.slots.val, s.worker_key ≠ w) := by
  unfold pool_queries.find_slot_index at hx
  obtain ⟨h1, h2⟩ := find_slot_index_loop_ok p w 0#usize hx
  refine ⟨h1, fun hn s hs => ?_⟩
  obtain ⟨k, hk, rfl⟩ := List.mem_iff_getElem.mp hs
  exact h2 hn k hk (by simp)

theorem remove_from_all_local_deques_loop_tasks (p : repo_pool.RepoPool) (k : task_key.TaskKey) (i : Usize)
    {rk mw v gpq v1 b} (hx : pool_queries.remove_from_all_local_deques_loop p k i = ok (rk, mw, v, gpq, v1, b)) :
    v1 = p.tasks := by
  unfold pool_queries.remove_from_all_local_deques_loop at hx
  dsimp only at hx
  split at hx
  · pmut hx
    pstep hx as ld hld
    pstep hx as i2 hi2
    have hi2' := uadd_eq_ok hi2
    have := remove_from_all_local_deques_loop_tasks _ k i2 hx
    simpa using this
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    exact hx.2.2.2.2.1.symm
termination_by p.slots.val.length - i.val
decreasing_by simp_all [alloc.vec.Vec.set_val_eq]; scalar_tac

/-- 全 deque からの除去は、タスク列と `max_workers` をそのまま保ち、スロットの核を変えない。 -/
theorem remove_from_all_local_deques_eq (p : repo_pool.RepoPool) (k : task_key.TaskKey) {p'}
    (hx : pool_queries.remove_from_all_local_deques p k = ok p') :
    p'.tasks = p.tasks ∧ p'.max_workers = p.max_workers ∧ slotsCore p' = slotsCore p := by
  have hc := remove_from_all_local_deques_core p k hx
  unfold pool_queries.remove_from_all_local_deques at hx
  pstep hx as ⟨rk, mw, v, gpq, v1, b⟩ hl
  simp only [ok_eq_ok_iff] at hx
  subst hx
  exact ⟨remove_from_all_local_deques_loop_tasks p k 0#usize hl, hc.mw, hc.slots⟩

/-- リース解放の結論形（タスク 1 件とスロット 1 件の位置更新）。 -/
theorem wf_release {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Usize}
    (hi : i.val < p.tasks.val.length) {l : lease.Lease} (hl : p.tasks.val[i.val].active_lease = some l) {j : Usize}
    (hj : j.val < p.slots.val.length) (hsj : p.slots.val[j.val].worker_key = l.worker_key) {y : task.Task}
    (hyk : y.key = p.tasks.val[i.val].key) (hyl : y.linked_issues = p.tasks.val[i.val].linked_issues)
    (hyb : y.blocked_by_issues = p.tasks.val[i.val].blocked_by_issues)
    (hyp : y.pr_number = p.tasks.val[i.val].pr_number) (hyn : y.active_lease = none) (hys : y.state ≠ .Assigned)
    (hya : isActive y.state = true → isActive p.tasks.val[i.val].state = true) {z : worker_slot.WorkerSlot}
    (hz : slotCore z = ⟨p.slots.val[j.val].worker_key, false, none⟩) {g : global_priority_queue.GlobalPriorityQueue} :
    WellFormed { p with global_queue := g, tasks := p.tasks.set i y, slots := p.slots.set j z } e :=
  wf_release_core h hi hl hj hsj hyk hyl hyb hyp hyn hys hya
    (by simp [tasksCore, alloc.vec.Vec.set_val_eq, List.map_set])
    (by simp [slotsCore, alloc.vec.Vec.set_val_eq, List.map_set, hz]) rfl

/-- `WellFormed` の下では、リースを持つタスクのワーカーのスロットが必ずある。 -/
theorem slot_of_lease {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Nat}
    (hi : i < p.tasks.val.length) {l : lease.Lease} (hl : p.tasks.val[i].active_lease = some l) :
    ∃ s ∈ p.slots.val, s.worker_key = l.worker_key :=
  let ⟨_, s, hs, hw, _⟩ := h.lease_to_slot _ (List.getElem_mem hi) l hl
  ⟨s, hs, hw⟩

theorem wf_verify_fencing_and_complete {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k ep closed now r} (h : WellFormed p e)
    (hx : fencing.verify_fencing_and_complete p k ep closed now = ok (r, p')) : WellFormed p' e := by
  unfold fencing.verify_fencing_and_complete at hx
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
        have hA : p.tasks.val[idx.val].state = .Assigned :=
          (h.assigned_iff_lease _ (List.getElem_mem hi)).mpr (by simp [hl])
        pstep hx as ac hac
        pmut hx
        pstep hx as p1 hp1
        unfold pool_queries.release_worker_slot at hp1
        pstep hp1 as o2 ho2
        obtain ⟨hs1, hs2⟩ := find_slot_index_ok _ _ ho2
        cases o2 with
        | none =>
          obtain ⟨s, hs, hsw⟩ := slot_of_lease h hi hl
          exact absurd hsw (hs2 rfl s (by simpa using hs))
        | some j =>
          obtain ⟨hj, hsj⟩ := hs1 j rfl
          simp only at hp1 hj hsj
          pmut hp1; pmut hp1
          simp only [ok_eq_ok_iff] at hp1
          subst hp1
          pstep hx as gq hgq
          pstep hx as out hout
          split at hx
          · pmut hx; pmut hx; pstep hx as rt hrt; pmut hx
            pfinish hx
            obtain ⟨-, rfl⟩ := hx
            refine wf_release h hi hl hj hsj ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_ <;> simp_all [slotCore, isLeased, isActive]
          · pmut hx; pmut hx; pmut hx
            pfinish hx
            obtain ⟨-, rfl⟩ := hx
            refine wf_release h hi hl hj hsj ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_ <;> simp_all [slotCore, isLeased, isActive]
  · pfinish hx
    obtain ⟨-, rfl⟩ := hx
    exact h

/-- リース解放の結論形（タスク列は元の列の 1 件更新、スロットの核は 1 件の解放）。 -/
theorem wf_release_q {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Usize}
    (hi : i.val < p.tasks.val.length) {l : lease.Lease} (hl : p.tasks.val[i.val].active_lease = some l) {j : Usize}
    (hj : j.val < p.slots.val.length) (hsj : p.slots.val[j.val].worker_key = l.worker_key) {y : task.Task}
    (hyk : y.key = p.tasks.val[i.val].key) (hyl : y.linked_issues = p.tasks.val[i.val].linked_issues)
    (hyb : y.blocked_by_issues = p.tasks.val[i.val].blocked_by_issues)
    (hyp : y.pr_number = p.tasks.val[i.val].pr_number) (hyn : y.active_lease = none) (hys : y.state ≠ .Assigned)
    (hya : isActive y.state = true → isActive p.tasks.val[i.val].state = true) {q : repo_pool.RepoPool}
    (hqs : slotsCore q = (slotsCore p).set j.val ⟨p.slots.val[j.val].worker_key, false, none⟩)
    (hqm : q.max_workers = p.max_workers) :
    WellFormed { q with tasks := p.tasks.set i y } e :=
  wf_release_core h hi hl hj hsj hyk hyl hyb hyp hyn hys hya
    (by simp [tasksCore, alloc.vec.Vec.set_val_eq, List.map_set]) (by simpa [slotsCore] using hqs) hqm

/-- 弱い更新の結論形（タスク列は元の列の 1 件更新、スロットの核は不変）。 -/
theorem wf_weak_q {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Usize}
    (hi : i.val < p.tasks.val.length) {y : task.Task} (hw : TWeak (taskCore p.tasks.val[i.val]) (taskCore y))
    {q : repo_pool.RepoPool} (hqs : slotsCore q = slotsCore p) (hqm : q.max_workers = p.max_workers) :
    WellFormed { q with tasks := p.tasks.set i y } e :=
  wf_weak_core h hi hw (by simp [tasksCore, alloc.vec.Vec.set_val_eq, List.map_set])
    (by simpa [slotsCore] using hqs) hqm

theorem slotsCore_set_release {p : repo_pool.RepoPool} {j : Usize} (hj : j.val < p.slots.val.length) :
    slotsCore { p with slots := p.slots.set j { p.slots.val[j.val] with state := .Idle, current_task := none } } =
      (slotsCore p).set j.val ⟨p.slots.val[j.val].worker_key, false, none⟩ := by
  simp [slotsCore, alloc.vec.Vec.set_val_eq, List.map_set, slotCore, isLeased]

theorem wf_transition_task_to_merged {p p1 : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {idx : Usize}
    {closed now out out1} (h : WellFormed p e) (hi : idx.val < p.tasks.val.length)
    (hx : merge_queue.transition_task_to_merged p idx closed now out = ok (p1, out1)) : WellFormed p1 e := by
  unfold merge_queue.transition_task_to_merged at hx
  pidx hx as hi0
  pstep hx as b hb
  rw [taskState_eq_eq, ok_eq_ok_iff] at hb
  subst hb
  split at hx
  · pfinish hx; obtain ⟨rfl, -⟩ := hx; exact h
  · rename_i hnc
    simp only [decide_eq_true_eq] at hnc
    have hact : isActive p.tasks.val[idx.val].state = true := by
      cases hs : p.tasks.val[idx.val].state <;> simp_all [isActive]
    pstep hx as pool1 hp1
    split at hp1
    · -- リースなし：弱い更新
      rename_i hnl
      have hnA : p.tasks.val[idx.val].state ≠ .Assigned := fun hA =>
        by have := (h.assigned_iff_lease _ (List.getElem_mem hi)).mp hA; simp [hnl] at this
      simp only [ok_eq_ok_iff] at hp1
      subst hp1
      pstep hx as gq hgq
      pstep hx as pool2 hp2
      obtain ⟨hp2t, hp2m, hp2s⟩ := remove_from_all_local_deques_eq _ _ hp2
      simp only at hp2t hp2m hp2s
      pidx hx as hi2
      pstep hx as b1 hb1
      split at hx
      · pmut hx; pmut hx; pstep hx as rt hrt; pmut hx
        pfinish hx
        obtain ⟨rfl, -⟩ := hx
        simp only [hp2t]
        refine wf_weak_q h hi ?_ (by rw [hp2s]; rfl) hp2m
        constructor <;> simp_all [taskCore, isActive, alloc.vec.Vec.set_val_eq]
      · pmut hx
        pidx hx as hi3
        pstep hx as v1 hv1
        pfinish hx
        obtain ⟨rfl, -⟩ := hx
        split at hv1
        · pmut hv1; pmut hv1
          simp only [ok_eq_ok_iff] at hv1
          subst hv1
          simp only [hp2t]
          refine wf_weak_q h hi ?_ (by rw [hp2s]; rfl) hp2m
          constructor <;> simp_all [taskCore, isActive, alloc.vec.Vec.set_val_eq]
        · simp only [ok_eq_ok_iff] at hv1
          subst hv1
          simp only [hp2t]
          refine wf_weak_q h hi ?_ (by rw [hp2s]; rfl) hp2m
          constructor <;> simp_all [taskCore, isActive, alloc.vec.Vec.set_val_eq]
    · -- リースあり：解放
      rename_i l hl
      have hA : p.tasks.val[idx.val].state = .Assigned :=
        (h.assigned_iff_lease _ (List.getElem_mem hi)).mpr (by simp [hl])
      pmut hp1
      unfold pool_queries.release_worker_slot at hp1
      pstep hp1 as o2 ho2
      obtain ⟨hs1, hs2⟩ := find_slot_index_ok _ _ ho2
      cases o2 with
      | none =>
        obtain ⟨s, hs, hsw⟩ := slot_of_lease h hi hl
        exact absurd hsw (hs2 rfl s (by simpa using hs))
      | some j =>
        obtain ⟨hj, hsj⟩ := hs1 j rfl
        simp only at hp1 hj hsj
        pmut hp1; pmut hp1
        simp only [ok_eq_ok_iff] at hp1
        subst hp1
        pstep hx as gq hgq
        pstep hx as pool2 hp2
        obtain ⟨hp2t, hp2m, hp2s⟩ := remove_from_all_local_deques_eq _ _ hp2
        simp only at hp2t hp2m hp2s
        pidx hx as hi2
        pstep hx as b1 hb1
        have hqs : slotsCore pool2 = (slotsCore p).set j.val ⟨p.slots.val[j.val].worker_key, false, none⟩ := by
          rw [hp2s]; exact slotsCore_set_release hj
        split at hx
        · pmut hx; pmut hx; pstep hx as rt hrt; pmut hx
          pfinish hx
          obtain ⟨rfl, -⟩ := hx
          simp only [hp2t]; pnorm
          refine wf_release_q h hi hl hj hsj ?_ ?_ ?_ ?_ ?_ ?_ ?_ hqs hp2m <;>
            simp_all [isActive, alloc.vec.Vec.set_val_eq]
        · pmut hx
          pidx hx as hi3
          pstep hx as v1 hv1
          pfinish hx
          obtain ⟨rfl, -⟩ := hx
          split at hv1
          · pmut hv1; pmut hv1
            simp only [ok_eq_ok_iff] at hv1
            subst hv1
            simp only [hp2t]; pnorm
            refine wf_release_q h hi hl hj hsj ?_ ?_ ?_ ?_ ?_ ?_ ?_ hqs hp2m <;>
              simp_all [isActive, alloc.vec.Vec.set_val_eq]
          · simp only [ok_eq_ok_iff] at hv1
            subst hv1
            simp only [hp2t]; pnorm
            refine wf_release_q h hi hl hj hsj ?_ ?_ ?_ ?_ ?_ ?_ ?_ hqs hp2m <;>
              simp_all [isActive, alloc.vec.Vec.set_val_eq]

theorem wf_on_merge_queue_merged {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {pr closed now r} (h : WellFormed p e)
    (hx : merge_queue.on_merge_queue_merged p pr closed now = ok (r, p')) : WellFormed p' e := by
  unfold merge_queue.on_merge_queue_merged at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    simp only at hx
    pstep hx as out hout
    pstep hx as ⟨p1, out1⟩ hp1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    rw [← hx.2]
    have hi : idx.val < p.tasks.val.length := by
      unfold merge_queue.transition_task_to_merged at hp1
      pstep hp1 as t ht
      exact (vec_index_eq_ok ht).1
    exact wf_transition_task_to_merged h hi hp1

theorem wf_transition_task_to_merge_queue {p p1 : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {idx : Usize} {obs out b out1} (h : WellFormed p e) (hi : idx.val < p.tasks.val.length)
    (hx : merge_queue.transition_task_to_merge_queue p idx obs out = ok (b, p1, out1)) : WellFormed p1 e := by
  unfold merge_queue.transition_task_to_merge_queue at hx
  pidx hx as hi0
  pstep hx as ⟨prev, b0⟩ hpb
  split at hx
  · pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact h
  · rename_i hb0
    have hact : isActive p.tasks.val[idx.val].state = true := by
      cases hs : p.tasks.val[idx.val].state <;> simp [hs] at hpb <;> simp_all [isActive]
    pstep hx as pool1 hp1
    split at hp1
    · rename_i hnl
      have hnA : p.tasks.val[idx.val].state ≠ .Assigned := fun hA =>
        by have := (h.assigned_iff_lease _ (List.getElem_mem hi)).mp hA; simp [hnl] at this
      simp only [ok_eq_ok_iff] at hp1
      subst hp1
      pstep hx as gq hgq
      pstep hx as pool2 hp2
      obtain ⟨hp2t, hp2m, hp2s⟩ := remove_from_all_local_deques_eq _ _ hp2
      simp only at hp2t hp2m hp2s
      pmut hx; pmut hx
      pfinish hx
      obtain ⟨-, rfl, -⟩ := hx
      simp only [hp2t]
      refine wf_weak_q h hi ?_ (by rw [hp2s]; rfl) hp2m
      constructor <;> simp_all [taskCore, isActive, alloc.vec.Vec.set_val_eq]
    · rename_i l hl
      have hA : p.tasks.val[idx.val].state = .Assigned :=
        (h.assigned_iff_lease _ (List.getElem_mem hi)).mpr (by simp [hl])
      simp only [hA, ok_eq_ok_iff, Prod.mk.injEq] at hpb
      obtain ⟨rfl, rfl⟩ := hpb
      pmut hp1
      pstep hp1 as o2 ho2
      obtain ⟨hs1, hs2⟩ := find_slot_index_ok _ _ ho2
      cases o2 with
      | none =>
        obtain ⟨s, hs, hsw⟩ := slot_of_lease h hi hl
        exact absurd hsw (hs2 rfl s (by simpa using hs))
      | some j =>
        obtain ⟨hj, hsj⟩ := hs1 j rfl
        simp only at hp1 hj hsj
        pmut hp1; pmut hp1
        pstep hp1 as b1 hb1
        have hp1c : pool1.tasks = p.tasks.set idx { p.tasks.val[idx.val] with active_lease := none } ∧
            pool1.max_workers = p.max_workers ∧
            slotsCore pool1 = (slotsCore p).set j.val ⟨p.slots.val[j.val].worker_key, false, none⟩ := by
          split at hp1
          · unfold pool_queries.spill_local_deque_to_global at hp1
            pmut hp1
            pstep hp1 as ⟨dr, ld⟩ hdr
            pstep hp1 as g2 hg2
            simp only [ok_eq_ok_iff] at hp1
            subst hp1
            refine ⟨rfl, rfl, ?_⟩
            rw [← slotsCore_set_release hj]
            simp [slotsCore, alloc.vec.Vec.set_val_eq, List.map_set, slotCore, isLeased]
          · simp only [ok_eq_ok_iff] at hp1
            subst hp1
            exact ⟨rfl, rfl, slotsCore_set_release hj⟩
        obtain ⟨hp1t, hp1m, hp1s⟩ := hp1c
        pstep hx as gq hgq
        pstep hx as pool2 hp2
        obtain ⟨hp2t, hp2m, hp2s⟩ := remove_from_all_local_deques_eq _ _ hp2
        simp only at hp2t hp2m hp2s
        pmut hx; pmut hx
        pfinish hx
        obtain ⟨-, rfl, -⟩ := hx
        simp only [hp2t, hp1t]
        pnorm
        refine wf_release_q h hi hl hj hsj ?_ ?_ ?_ ?_ ?_ ?_ ?_ (by rw [hp2s]; exact hp1s) (by rw [hp2m]; exact hp1m) <;>
          simp_all [isActive, alloc.vec.Vec.set_val_eq]

theorem advance_observation_watermark_core {t t' : task.Task} {obs st}
    (hx : merge_queue.advance_observation_watermark t obs st = ok t') : taskCore t' = taskCore t := by
  unfold merge_queue.advance_observation_watermark at hx
  pstep hx as ⟨o, nw⟩ hon
  split at hx <;> simp only [ok_eq_ok_iff] at hx <;> subst hx <;> rfl

theorem wf_on_merge_queue_entered {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {pr obs r}
    (h : WellFormed p e) (hx : merge_queue.on_merge_queue_entered p pr obs = ok (r, p')) : WellFormed p' e := by
  unfold merge_queue.on_merge_queue_entered at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    simp only at hx
    pstep hx as out hout
    pidx hx as hi
    pstep hx as b hb
    split at hx
    · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact h
    · pstep hx as ⟨b1, p1, out1⟩ hp1
      have hw1 := wf_transition_task_to_merge_queue h hi hp1
      split at hx
      · pmut hx
        pstep hx as t2 ht2
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl⟩ := hx
        exact wellFormed_congr (p := p1) (tasksCore_set (fun _ => advance_observation_watermark_core ht2)) rfl rfl hw1
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl⟩ := hx
        exact hw1

end WorkstealDomainProofs

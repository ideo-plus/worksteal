import WorkstealDomainProofs.Preservation.Release

/-! 外部要因による `Escalated`（`escalate_task`）と、`Escalated` の手動完了（`complete_escalated_task`）の保存。

`escalate_task` は、有効リースがあればリースを外して担当スロットを `Idle` へ戻し（完了報告と同じ解放の形）、
なければタスク 1 件の状態だけを `Escalated` へ弱める。`complete_escalated_task` は `Escalated` のタスクを
`Completed` へ弱める（`Completed` は排他条件から外れるだけである）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem wf_escalate_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {c} {r} (h : WellFormed p e)
    (hx : task_ops.escalate_task p k c = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.escalate_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    simp only at hx
    pidx hx as hi
    pstep hx as ⟨prev, b⟩ hpb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
    rename_i hbf
    have hact : isActive p.tasks.val[idx.val].state = true := by
      cases hs : p.tasks.val[idx.val].state <;> simp_all [isActive]
    clear hpb
    pstep hx as reason hreason
    pstep hx as out hout
    pstep hx as ⟨pool1, out1⟩ hp1
    split at hp1
    · -- リースなし：弱い更新
      rename_i hnl
      have hnA : p.tasks.val[idx.val].state ≠ .Assigned := fun hA =>
        by have := (h.assigned_iff_lease _ (List.getElem_mem hi)).mp hA; simp [hnl] at this
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
      obtain ⟨rfl, rfl⟩ := hp1
      pstep hx as gq hgq
      pmut hx; pmut hx
      pfinish hx
      obtain ⟨-, rfl⟩ := hx
      wf_weak_close h hi
    · -- リースあり：解放
      rename_i l hl
      pmut hp1
      pstep hp1 as p2 hp2
      unfold pool_queries.release_worker_slot at hp2
      pstep hp2 as o2 ho2
      obtain ⟨hs1, hs2⟩ := find_slot_index_ok _ _ ho2
      cases o2 with
      | none =>
        obtain ⟨s, hs, hsw⟩ := slot_of_lease h hi hl
        exact absurd hsw (hs2 rfl s (by simpa using hs))
      | some j =>
        obtain ⟨hj, hsj⟩ := hs1 j rfl
        simp only at hp2 hj hsj
        pmut hp2; pmut hp2
        simp only [ok_eq_ok_iff] at hp2
        subst hp2
        pstep hp1 as out2 hout2
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hp1
        obtain ⟨rfl, rfl⟩ := hp1
        pstep hx as gq hgq
        pmut hx; pmut hx
        pfinish hx
        obtain ⟨-, rfl⟩ := hx
        refine wf_release h hi hl hj hsj ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_ <;>
          simp_all [slotCore, isLeased, isActive, alloc.vec.Vec.set_val_eq]

theorem wf_complete_escalated_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {r} (h : WellFormed p e)
    (hx : task_ops.complete_escalated_task p k = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.complete_escalated_task at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    simp only at hx
    pidx hx as hi
    pstep hx as b hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
    · rename_i hne
      have hst := state_of_ne_false hb hne
      pmut hx; pmut hx; pstep hx as rt hrt; pmut hx
      pstep hx as gq hgq
      pstep hx as pool1 hp1
      pfinish hx
      obtain ⟨-, rfl⟩ := hx
      refine (remove_from_all_local_deques_core _ _ hp1).wf ?_
      wf_weak_close h hi

end WorkstealDomainProofs

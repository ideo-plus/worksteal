import WorkstealDomainProofs.Preservation.Frame
import WorkstealDomainProofs.Spec.Eq

/-! タスク 1 件の状態だけを弱める遷移（手動完了・復帰・閉じ漏れ照合・Merge Queue 脱落）と PR 紐付けの保存。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- タスク 1 件の弱い更新の後も `WellFormed` が成り立つ。 -/
theorem wf_set_weak {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Usize}
    (hi : i.val < p.tasks.val.length) {y : task.Task} (hw : TWeak (taskCore p.tasks.val[i.val]) (taskCore y))
    {g : global_priority_queue.GlobalPriorityQueue} :
    WellFormed { p with global_queue := g, tasks := p.tasks.set i y } e := by
  rw [wellFormed_iff_core] at h ⊢
  have e1 : tasksCore { p with global_queue := g, tasks := p.tasks.set i y } =
      (tasksCore p).set i.val (taskCore y) := by
    simp [tasksCore, alloc.vec.Vec.set_val_eq, List.map_set]
  rw [e1]
  exact wfcore_set_weak h (by simpa [tasksCore] using hi) (by simpa [tasksCore] using hw)

/-- 状態の比較 `t.state ≠ s` の結果から状態を読み取る。 -/
theorem state_of_ne_false {a b : task_state.TaskState} {r : Bool}
    (h : core.cmp.PartialEq.ne.trait_default task_state.TaskState.Insts.CoreCmpPartialEqTaskState a b = ok r)
    (hr : ¬ r = true) : a = b := by
  rw [taskState_ne_eq, ok_eq_ok_iff] at h
  subst h
  simpa using hr

/-- 弱い更新の結論を閉じる：同じ位置への更新を 1 回にまとめ、核の比較を計算する。 -/
macro "wf_weak_close " h:ident hi:ident : tactic =>
  `(tactic| (try simp only [WorkstealDomainProofs.vec_set_set]
             apply WorkstealDomainProofs.wf_set_weak $h $hi
             constructor <;>
               simp_all [WorkstealDomainProofs.taskCore, alloc.vec.Vec.set_val_eq, WorkstealDomainProofs.isActive]))

theorem wf_complete_awaiting_task_manually {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {r} (h : WellFormed p e)
    (hx : task_ops.complete_awaiting_task_manually p k = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.complete_awaiting_task_manually at hx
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
      pfinish hx
      obtain ⟨-, rfl⟩ := hx
      wf_weak_close h hi

theorem wf_recover_escalated_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {r} (h : WellFormed p e)
    (hx : task_ops.recover_escalated_task p k = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.recover_escalated_task at hx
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
      pmut hx; pstep hx as rt hrt; pidx hx as hi2; pstep hx as b1 hb1
      pstep hx as ns hns
      pmut hx; pstep hx as b2 hb2
      pstep hx as pool1 hp1
      pfinish hx
      obtain ⟨-, rfl⟩ := hx
      split at hns <;> simp only [ok_eq_ok_iff] at hns <;> subst hns <;> split at hp1 <;>
        first
        | (simp only [ok_eq_ok_iff] at hp1; subst hp1; wf_weak_close h hi)
        | (refine (requeue_runnable_task_core _ _ hp1).wf ?_; wf_weak_close h hi)

theorem wf_verify_merged_issue_closures {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {closed} {g now} {r} (h : WellFormed p e)
    (hx : task_ops.verify_merged_issue_closures p k closed g now = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.verify_merged_issue_closures at hx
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
      pstep hx as out hout
      pstep hx as b1 hb1
      split at hx
      · pmut hx; pmut hx; pstep hx as rt hrt; pmut hx
        pfinish hx
        obtain ⟨-, rfl⟩ := hx
        wf_weak_close h hi
      · pstep hx as sn hsn
        split at hx
        · pstep hx as un hun
          pmut hx
          pfinish hx
          obtain ⟨-, rfl⟩ := hx
          wf_weak_close h hi
        · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h

set_option maxHeartbeats 1000000 in
/-- Merge Queue 脱落の失敗遷移は、`InMergeQueue` のタスクを `Escalated` / `Queued` / `Cooldown` へ弱める。 -/
theorem wf_apply_ejection_to_task {p p1 : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {idx : Usize}
    {pr reason rp now out out1} (h : WellFormed p e) (hi : idx.val < p.tasks.val.length)
    (hst : p.tasks.val[idx.val].state = .InMergeQueue)
    (hx : merge_queue.apply_ejection_to_task p idx pr reason rp now out = ok (p1, out1)) : WellFormed p1 e := by
  unfold merge_queue.apply_ejection_to_task at hx
  pidx hx as hi0
  pmut hx; pidx hx as hi1
  pstep hx as att hatt
  pmut hx; pmut hx
  pstep hx as o1 ho1
  pstep hx as rl hrl
  pstep hx as b hb
  split at hx
  · pmut hx; pmut hx
    pfinish hx
    obtain ⟨rfl, -⟩ := hx
    wf_weak_close h hi
  · pstep hx as bo hbo
    pstep hx as n hn
    split at hx
    · pmut hx; pmut hx
      pfinish hx
      obtain ⟨rfl, -⟩ := hx
      wf_weak_close h hi
    · pmut hx; pstep hx as ts hts; pmut hx
      pfinish hx
      obtain ⟨rfl, -⟩ := hx
      wf_weak_close h hi

theorem wf_on_merge_queue_ejected {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {pr reason rp now} {r} (h : WellFormed p e)
    (hx : merge_queue.on_merge_queue_ejected p pr reason rp now = ok (r, p')) : WellFormed p' e := by
  unfold merge_queue.on_merge_queue_ejected at hx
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
      pstep hx as out hout
      pstep hx as ⟨p1, out1⟩ hej
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      rw [← hx.2]
      exact wf_apply_ejection_to_task h hi hst hej

end WorkstealDomainProofs

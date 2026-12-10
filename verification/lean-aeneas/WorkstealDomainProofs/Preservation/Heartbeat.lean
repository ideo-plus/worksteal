import WorkstealDomainProofs.Preservation.Release
import WorkstealDomainProofs.Theorems.StaleEpoch

/-! 複合ハートビート評価（`evaluate_heartbeat`）の保存。

プールを変える分岐は、失効（`fault_worker_and_release`）・リース延長・猶予期限の設定の 3 種だけである。
失効は、担当スロットを `Faulted`・担当なしへ、タスクをリースなし・`Escalated` / `Queued` / `Cooldown` へ移す
リース解放であり、`wf_release_q` で閉じる。延長と猶予の設定はリースの核を変えない。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 稼働スロットが担当するタスクのリースは、そのスロットのワーカーのもの。 -/
theorem lease_wk_of_slot {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {j : Nat}
    (hj : j < p.slots.val.length) {k : task_key.TaskKey} (hk : p.slots.val[j].current_task = some k) {i : Nat}
    (hi : i < p.tasks.val.length) (hik : p.tasks.val[i].key = k) {l : lease.Lease}
    (hl : p.tasks.val[i].active_lease = some l) : l.worker_key = p.slots.val[j].worker_key := by
  obtain ⟨-, t, ht, htk, l', hl', hw⟩ := h.slot_to_lease _ (List.getElem_mem hj) k hk
  obtain ⟨i', hi', rfl⟩ := List.mem_iff_getElem.mp ht
  have hii : i' = i := nodup_map_index_eq h.task_keys_nodup hi' hi (by rw [htk, hik])
  subst hii
  rw [hl] at hl'
  cases hl'
  exact hw

/-- deque の中身を `global_queue` へ移しても、タスク列とスロットの核は変わらない。 -/
theorem spill_local_deque_to_global_eq {p p' : repo_pool.RepoPool} {j : Usize}
    (hx : pool_queries.spill_local_deque_to_global p j = ok p') :
    ∃ sl gq, p' = { p with slots := sl, global_queue := gq } ∧ sl.val.map slotCore = p.slots.val.map slotCore := by
  unfold pool_queries.spill_local_deque_to_global at hx
  pmut hx
  pstep hx as ⟨dr, ld⟩ hdr
  pstep hx as g hg
  simp only [ok_eq_ok_iff] at hx
  subst hx
  refine ⟨_, _, rfl, ?_⟩
  rw [alloc.vec.Vec.set_val_eq]
  exact map_set_of_eq _ _ _ _ (fun _ => rfl)

/-- 残りの `bind` を、`Vec.index_mut` は更新へ、`Vec.index` は読み取りへ置き換えながらすべて剥がす。 -/
macro "pall " hx:ident : tactic =>
  `(tactic| (repeat (first
                | pmut $hx:ident
                | (rw [WorkstealDomainProofs.bind_tc_eq_ok] at $hx:ident; obtain ⟨_, hm, $hx⟩ := $hx;
                   obtain ⟨_, h1⟩ := WorkstealDomainProofs.vec_index_eq_ok hm; subst h1; clear hm;
                   try simp only [Aeneas.Std.uncurry_apply_pair, WorkstealDomainProofs.vec_set_set,
                     WorkstealDomainProofs.vec_set_getElem_self] at $hx:ident)
                | (rw [WorkstealDomainProofs.bind_tc_eq_ok] at $hx:ident; obtain ⟨_, _, $hx⟩ := $hx;
                   try simp only [Aeneas.Std.uncurry_apply_pair, WorkstealDomainProofs.vec_set_set,
                     WorkstealDomainProofs.vec_set_getElem_self] at $hx:ident))
             try simp only [WorkstealDomainProofs.ok_eq_ok_iff, Prod.mk.injEq] at $hx:ident))

/-- 失効の結果の形：スロット 1 件の解放（`Faulted`・担当なし）と、タスク 1 件のリースなし・非 `Assigned` への更新。 -/
theorem fault_worker_and_release_shape {p p' : repo_pool.RepoPool} {si ti : Usize} {l : lease.Lease} {rp now o}
    (hsi : si.val < p.slots.val.length) (hti : ti.val < p.tasks.val.length)
    (hx : scheduling.fault_worker_and_release p si ti l rp now = ok (o, p')) :
    ∃ (y : task.Task) (sl : alloc.vec.Vec worker_slot.WorkerSlot) (gq : global_priority_queue.GlobalPriorityQueue),
      p' = { p with slots := sl, global_queue := gq, tasks := p.tasks.set ti y } ∧
      sl.val.map slotCore = (slotsCore p).set si.val ⟨p.slots.val[si.val].worker_key, false, none⟩ ∧
      y.key = p.tasks.val[ti.val].key ∧ y.linked_issues = p.tasks.val[ti.val].linked_issues ∧
      y.blocked_by_issues = p.tasks.val[ti.val].blocked_by_issues ∧ y.pr_number = p.tasks.val[ti.val].pr_number ∧
      y.active_lease = none ∧ (y.state = .Escalated ∨ y.state = .Queued ∨ y.state = .Cooldown) := by
  unfold scheduling.fault_worker_and_release at hx
  pidx hx as hsi0
  pidx hx as hti0
  pmut hx
  pmut hx
  pstep hx as pool1 hp1
  obtain ⟨sl, gq, rfl, hsl⟩ := spill_local_deque_to_global_eq hp1
  have hsl' : sl.val.map slotCore = (slotsCore p).set si.val ⟨p.slots.val[si.val].worker_key, false, none⟩ := by
    rw [hsl]
    simp [slotsCore, alloc.vec.Vec.set_val_eq, List.map_set, slotCore, isLeased]
  pall hx
  split at hx
  · pall hx
    obtain ⟨-, rfl⟩ := hx
    exact ⟨_, sl, gq, rfl, hsl', rfl, rfl, rfl, rfl, rfl, Or.inl rfl⟩
  · pall hx
    split at hx
    · pall hx
      obtain ⟨-, rfl⟩ := hx
      exact ⟨_, sl, _, rfl, hsl', rfl, rfl, rfl, rfl, rfl, Or.inr (Or.inl rfl)⟩
    · pall hx
      obtain ⟨-, rfl⟩ := hx
      exact ⟨_, sl, gq, rfl, hsl', rfl, rfl, rfl, rfl, rfl, Or.inr (Or.inr rfl)⟩

/-- 失効は、担当タスクのリースとそのワーカーのスロットを解放する。 -/
theorem wf_fault_worker_and_release {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {si ti : Usize}
    {l : lease.Lease} {rp now o} (h : WellFormed p e) (hsi : si.val < p.slots.val.length)
    (hti : ti.val < p.tasks.val.length) (hl : p.tasks.val[ti.val].active_lease = some l)
    (hwk : p.slots.val[si.val].worker_key = l.worker_key)
    (hx : scheduling.fault_worker_and_release p si ti l rp now = ok (o, p')) : WellFormed p' e := by
  obtain ⟨y, sl, gq, rfl, hsl, hyk, hyl, hyb, hyp, hyn, hys⟩ := fault_worker_and_release_shape hsi hti hx
  have hyA : y.state ≠ .Assigned := by rcases hys with h1 | h1 | h1 <;> simp [h1]
  have hA : p.tasks.val[ti.val].state = .Assigned :=
    (h.assigned_iff_lease _ (List.getElem_mem hti)).mpr (by simp [hl])
  exact wf_release_q (q := { p with slots := sl, global_queue := gq }) h hti hl hsi hwk hyk hyl hyb hyp hyn hyA
    (fun _ => by simp [hA, isActive])
    (by simpa [slotsCore] using hsl) rfl

/-- リースの活動時刻と猶予期限だけを変えた更新は核を変えない。 -/
theorem wf_set_lease_meta {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {ti : Usize}
    {l : lease.Lease} (hl : ∀ hti : ti.val < p.tasks.val.length, p.tasks.val[ti.val].active_lease = some l)
    {x : task.Task} (hx : ∀ hti : ti.val < p.tasks.val.length,
      taskCore x = taskCore { p.tasks.val[ti.val] with active_lease := some l }) :
    WellFormed { p with tasks := p.tasks.set ti x } e :=
  CoreEq.wf ⟨tasksCore_set (fun hti => by
    rw [hx hti]
    have := hl hti
    simp [taskCore, this]), rfl, rfl⟩ h

theorem wf_evaluate_idle_or_completed_grace {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {si ti : Usize} {l : lease.Lease} {hbp rp now o} (h : WellFormed p e) (hsi : si.val < p.slots.val.length)
    (hti : ti.val < p.tasks.val.length) (hl : p.tasks.val[ti.val].active_lease = some l)
    (hwk : p.slots.val[si.val].worker_key = l.worker_key)
    (hx : scheduling.evaluate_idle_or_completed_grace p si ti l hbp rp now = ok (o, p')) : WellFormed p' e := by
  unfold scheduling.evaluate_idle_or_completed_grace at hx
  split at hx
  · pall hx
    obtain ⟨-, rfl⟩ := hx
    exact wf_set_lease_meta h (fun _ => hl) (fun _ => by simp [taskCore, leaseCore])
  · pstep hx as b hb
    split at hx
    · exact wf_fault_worker_and_release h hsi hti hl hwk hx
    · pall hx
      obtain ⟨-, rfl⟩ := hx
      exact h

set_option maxHeartbeats 1000000 in
theorem wf_evaluate_heartbeat {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {w sig hbp rp now r}
    (h : WellFormed p e) (hx : scheduling.evaluate_heartbeat p w sig hbp rp now = ok (r, p')) : WellFormed p' e := by
  unfold scheduling.evaluate_heartbeat at hx
  pstep hx as o ho
  obtain ⟨hs1, -⟩ := find_slot_index_ok _ _ ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some si =>
    obtain ⟨hsi, -⟩ := hs1 si rfl
    simp only at hx
    pidx hx as hsi0
    pstep hx as b hb
    split at hx
    swap
    · pall hx; obtain ⟨-, rfl⟩ := hx; exact h
    split at hx
    · pall hx; obtain ⟨-, rfl⟩ := hx; exact h
    rename_i k hk
    pstep hx as o1 ho1
    have ho1' := spec_of_eq_ok (find_task_index_spec p k) ho1
    cases o1 with
    | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
    | some ti =>
      simp only at hx
      pidx hx as hti
      have hkey : p.tasks.val[ti.val].key = k := by
        obtain ⟨hj, hk'⟩ := findKey_some (l := p.tasks.val) (k := k) (j := ti.val) (by simpa using ho1'.symm)
        exact hk'
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
      rename_i l hl
      have hwk : p.slots.val[si.val].worker_key = l.worker_key :=
        (lease_wk_of_slot h hsi hk hti hkey hl).symm
      repeat' (first
        | (pall hx; obtain ⟨-, rfl⟩ := hx; exact h)
        | (pstep hx as ⟨o2, p2⟩ hf; pall hx; obtain ⟨-, rfl⟩ := hx;
           exact wf_fault_worker_and_release h hsi hti hl hwk hf)
        | (pstep hx as ⟨o2, p2⟩ hf; pall hx; obtain ⟨-, rfl⟩ := hx;
           exact wf_evaluate_idle_or_completed_grace h hsi hti hl hwk hf)
        | (pall hx; obtain ⟨-, rfl⟩ := hx;
           exact wf_set_lease_meta h (fun _ => hl) (fun _ => by simp [taskCore, leaseCore]))
        | pstep hx as ⟨xa, xb⟩ hxx
        | split at hx)

end WorkstealDomainProofs

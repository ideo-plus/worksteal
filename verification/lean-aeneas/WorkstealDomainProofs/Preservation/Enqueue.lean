import WorkstealDomainProofs.Preservation.TaskOps
import WorkstealDomainProofs.Spec.Normalize
import WorkstealDomainProofs.Spec.Queries

/-! タスク投入（`enqueue_task`）の保存：新しいタスクは正規化済み（狭義昇順・自己依存なし）・未割当・PR なしで、
既存のアクティブなタスクと Issue を共有しない。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem sortedNodup_filter {l : List Nat} (h : SortedNodup l) (f : Nat → Bool) : SortedNodup (l.filter f) :=
  h.sublist List.filter_sublist

/-- `Task::new` の結果：キー・正規化済みの Issue 列・自己依存なし・未割当・PR なし。 -/
theorem task_new_ok {key raw_l par raw_b pri} {t : task.Task}
    (hx : task.Task.new key raw_l par raw_b pri = ok t) :
    t.key = key ∧ SortedNodup (issuesN t.linked_issues) ∧ (∀ x, x ∈ t.linked_issues.val ↔ x ∈ raw_l.val) ∧
    SortedNodup (issuesN t.blocked_by_issues) ∧
    (issuesN t.blocked_by_issues).Disjoint (issuesN t.linked_issues) ∧
    t.active_lease = none ∧ t.pr_number = none ∧ (t.state = .Queued ∨ t.state = .Blocked) := by
  unfold task.Task.new at hx
  pstep hx as lk hlk
  obtain ⟨hlks, hlkm⟩ := normalize_issue_list_ok _ hlk
  pstep hx as bl hbl
  unfold issue_set.filter_internal_blockers at hbl
  pstep hbl as nl hnl
  pstep hbl as nb hnb
  obtain ⟨hnls, hnlm⟩ := normalize_issue_list_ok _ hnl
  obtain ⟨hnbs, -⟩ := normalize_issue_list_ok _ hnb
  have hf := filter_internal_blockers_loop_ok nl nb _ 0#usize hnls (by simp [nv]) hbl
  pstep hx as b hb
  pstep hx as st hst
  pstep hx as rt hrt
  simp only [ok_eq_ok_iff] at hx
  subst hx
  refine ⟨rfl, hlks, hlkm, ?_, ?_, rfl, rfl, ?_⟩
  · rw [← nv_eq_issuesN, hf]; exact sortedNodup_filter hnbs _
  · rw [← nv_eq_issuesN, ← nv_eq_issuesN, hf]
    intro x hx hxl
    simp only [List.mem_filter, decide_eq_true_eq] at hx
    apply hx.2
    obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hxl
    exact List.mem_map.mpr ⟨y, (hnlm y).mpr (by simpa [vec_deref_val] using hy), rfl⟩
  · split at hst <;> simp only [ok_eq_ok_iff] at hst <;> simp [← hst]

theorem findKey_none {l : List task.Task} {k : task_key.TaskKey} (h : findKey l k = none) :
    ∀ t ∈ l, t.key ≠ k := by
  unfold findKey at h
  intro t ht hk
  rw [List.findIdx?_eq_none_iff] at h
  have := h t ht
  simp [hk] at this

theorem wf_enqueue_task {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {k l par b pri r}
    (h : WellFormed p e) (hx : task_ops.enqueue_task p k l par b pri = ok (r, p')) : WellFormed p' e := by
  unfold task_ops.enqueue_task at hx
  pstep hx as dup hdup
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  rename_i hdf
  have hnew : ∀ t ∈ p.tasks.val, t.key ≠ k := by
    unfold pool_queries.has_duplicate_task_key at hdup
    pstep hdup as o ho
    have ho' := spec_of_eq_ok (find_task_index_spec p k) ho
    cases o with
    | none => exact findKey_none (by simpa using ho'.symm)
    | some _ => simp only [ok_eq_ok_iff] at hdup; subst hdup; simp at hdf
  pstep hx as t ht
  obtain ⟨htk, hls, -, hbs, hbd, hln, hpn, hst⟩ := task_new_ok ht
  pstep hx as b1 hb1
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  rename_i hbf
  -- 衝突検査が偽なので、既存のアクティブなタスクと Issue を共有しない
  have hdis : ∀ j (hj : j < p.tasks.val.length), isActive p.tasks.val[j].state = true →
      (issuesN p.tasks.val[j].linked_issues).Disjoint (issuesN t.linked_issues) := by
    unfold pool_queries.has_active_issue_conflict at hb1
    pstep hb1 as em hem
    split at hb1
    · rename_i hemp
      simp only [core.slice.Slice.is_empty, ok_eq_ok_iff] at hem
      subst hem
      have : t.linked_issues.val = [] := by simpa [vec_deref_val] using hemp
      intro j hj _
      simp [issuesN, this]
    · have hb1' : b1 = false := by simpa using hbf
      subst hb1'
      have := has_active_issue_conflict_loop_ok p _ none 0#usize
        (by simpa [vec_deref_val, nv_eq_issuesN] using hls) (fun t ht => h.linked_sorted t ht) hb1
      intro j hj hact
      simpa [vec_deref_val, nv_eq_issuesN] using this j hj (by simp) (by simp) hact
  pstep hx as v hv
  have hvv := vec_push_eq_ok hv
  pstep hx as b2 hb2
  pstep hx as gq hgq
  pfinish hx
  obtain ⟨-, rfl⟩ := hx
  rw [wellFormed_iff_core] at h ⊢
  have e1 : tasksCore { p with global_queue := gq, tasks := v } = tasksCore p ++ [taskCore t] := by
    simp [tasksCore, hvv]
  have e2 : slotsCore { p with global_queue := gq, tasks := v } = slotsCore p := rfl
  rw [e1, e2]
  refine wfcore_push h (taskCore t) ?_ (by simp [taskCore, hln]) ?_ (by simpa [taskCore] using hls)
    (by simpa [taskCore] using hbs) (by simpa [taskCore] using hbd) ?_ ?_
  · intro t' ht'
    obtain ⟨t0, ht0, rfl⟩ := List.mem_map.mp ht'
    simpa [taskCore, htk] using hnew t0 ht0
  · rcases hst with hs | hs <;> simp [taskCore, hs]
  · intro t' ht' ha _
    obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.mp ht'
    simp only [tasksCore, List.getElem_map] at ha ⊢
    simpa [taskCore] using hdis j (by simpa [tasksCore] using hj) (by simpa [taskCore] using ha)
  · intro _ _ _ _ n _; simp [taskCore, hpn]

end WorkstealDomainProofs

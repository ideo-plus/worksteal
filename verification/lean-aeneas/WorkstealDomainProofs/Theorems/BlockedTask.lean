import WorkstealDomainProofs.Theorems.Common

/-! 定理 4 `blocked_task_never_assigned`（状態の性質）：未解決の外部依存（`blocked_by_issues`）を 1 件でも
持つタスクは `Assigned` でない（`REQ-WS-008`、`REQ-WS-035`）。

遷移側：公開 27 遷移の後も未解決依存を持つタスクは `Assigned` でなく（`blocked_task_never_assigned_step`）、
割当（`schedule_next` / `steal_task` / `schedule_and_steal`）が `Assigned` にしたタスクは遷移前から未解決依存を持たない。
任意の到達可能状態での主張は `Theorems/Reachable.lean` の `blocked_task_never_assigned_reachable`。

`blocked_by_issues` は GitHub 上で未 `CLOSED` かつ `linked_issues` 外の依存だけを表す（`filter_internal_blockers`
と Shell が渡す観測で正規化される）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem blocked_task_never_assigned {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) : ∀ t ∈ p.tasks.val, t.blocked_by_issues.val ≠ [] → t.state ≠ .Assigned :=
  fun t ht hb ha => hb (h.assigned_unblocked t ht ha)

/-- 定理 4（遷移形）：公開 27 遷移の後も、未解決依存を持つタスクは `Assigned` でない。 -/
theorem blocked_task_never_assigned_step {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (hs : Step p e p' e') :
    ∀ t ∈ p'.tasks.val, t.blocked_by_issues.val ≠ [] → t.state ≠ .Assigned :=
  blocked_task_never_assigned (wellFormed_step h hs)

/-- 割当本体は各タスクの `blocked_by_issues` を変えない。 -/
theorem assign_blocked_eq {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {si ti : Usize}
    {now r} (hx : scheduling.assign_task_to_slot p si ti e now = ok (r, p', e')) :
    p'.tasks.val.map (·.blocked_by_issues) = p.tasks.val.map (·.blocked_by_issues) := by
  unfold scheduling.assign_task_to_slot at hx
  pstep hx as rr hrr
  pstep hx as cf hcf
  cases cf with
  | Break res =>
    simp only at hx
    pfinish hx
    obtain ⟨-, rfl, -⟩ := hx
    rfl
  | Continue val =>
    simp only at hx
    pidx hx as hsi0
    pidx hx as hti0
    pstep hx as a ha
    pstep hx as rs hrs
    pstep hx as gpq hgpq
    pstep hx as v hv
    pmut hx
    pstep hx as l hl
    pmut hx; pmut hx; pmut hx
    pstep hx as o0 ho0
    pstep hx as o1 ho1
    pstep hx as o2 ho2
    split at hx <;>
    · pstep hx as o3 ho3
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, -⟩ := hx
      simp only [alloc.vec.Vec.set_val_eq]
      exact map_set_of_eq _ _ _ _ (fun _ => rfl)

theorem schedule_next_blocked_eq {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (hx : scheduling.schedule_next p w hb gp e now = ok (r, p', e')) :
    p'.tasks.val.map (·.blocked_by_issues) = p.tasks.val.map (·.blocked_by_issues) := by
  unfold scheduling.schedule_next at hx
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, -⟩ := hx; rfl)
    | exact assign_blocked_eq hx
    | (split at hx)
    | (pstep hx as x hx'))

theorem steal_task_blocked_eq {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (hx : scheduling.steal_task p w hb gp e now = ok (r, p', e')) :
    p'.tasks.val.map (·.blocked_by_issues) = p.tasks.val.map (·.blocked_by_issues) := by
  unfold scheduling.steal_task at hx
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, -⟩ := hx; rfl)
    | exact assign_blocked_eq hx
    | (split at hx)
    | (pstep hx as x hx'))

theorem assigned_only_unblocked_of {p p' : repo_pool.RepoPool} {e' : fencing_epoch.FencingEpoch}
    (hwf : WellFormed p' e')
    (hbl : p'.tasks.val.map (·.blocked_by_issues) = p.tasks.val.map (·.blocked_by_issues)) :
    ∀ i (hi : i < p.tasks.val.length) (hi' : i < p'.tasks.val.length),
      p'.tasks.val[i].state = .Assigned → p.tasks.val[i].blocked_by_issues.val = [] := by
  intro i hi hi' ha
  have hb := hwf.assigned_unblocked _ (List.getElem_mem hi') ha
  have he := congrArg (fun l => l[i]?) hbl
  simp only [List.getElem?_map, List.getElem?_eq_getElem hi, List.getElem?_eq_getElem hi', Option.map_some,
    Option.some.injEq] at he
  rw [← he]
  exact hb

/-- 定理 4（割当経路）：`schedule_next` が `Assigned` にしたタスクは、遷移前に未解決依存を持たない。 -/
theorem schedule_next_assigns_only_unblocked {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    {w hb gp now r} (h : WellFormed p e) (hx : scheduling.schedule_next p w hb gp e now = ok (r, p', e')) :
    ∀ i (hi : i < p.tasks.val.length) (hi' : i < p'.tasks.val.length),
      p'.tasks.val[i].state = .Assigned → p.tasks.val[i].blocked_by_issues.val = [] :=
  assigned_only_unblocked_of (wf_schedule_next h hx) (schedule_next_blocked_eq hx)

/-- 定理 4（割当経路）：`steal_task` が `Assigned` にしたタスクは、遷移前に未解決依存を持たない。 -/
theorem steal_task_assigns_only_unblocked {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    {w hb gp now r} (h : WellFormed p e) (hx : scheduling.steal_task p w hb gp e now = ok (r, p', e')) :
    ∀ i (hi : i < p.tasks.val.length) (hi' : i < p'.tasks.val.length),
      p'.tasks.val[i].state = .Assigned → p.tasks.val[i].blocked_by_issues.val = [] :=
  assigned_only_unblocked_of (wf_steal_task h hx) (steal_task_blocked_eq hx)

end WorkstealDomainProofs

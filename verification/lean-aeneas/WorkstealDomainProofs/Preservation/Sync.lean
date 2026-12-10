import WorkstealDomainProofs.Preservation.Heartbeat
import WorkstealDomainProofs.Preservation.Loops
import WorkstealDomainProofs.Preservation.TaskOps
import WorkstealDomainProofs.Preservation.Enqueue

/-! GitHub 観測の適用（`apply_github_observation`）の保存。

既存タスクへの観測は、メタデータ更新（`linked_issues`・依存・PR・優先度）→ 依存同期 → 観測状態の適用 → 依存同期の
順に進む。メタデータ更新と依存同期は、タスク列の中では位置 `i` のタスクだけを書き換える（一方で `global_queue` や
各スロットの `local_deque` は更新されうる。これらは `WellFormed` の核に入らない）。そこで、元のプール `p` に対して
「位置 `i` を `y` に置き換えても `WellFormed` が保たれる」条件 `TaskOk p i y` を不変条件にして、更新を 1 段ずつ追う。
Issue と PR の衝突検査は元のプールで行われ、位置 `i` 以外のタスクは途中で変わらないので、検査結果をそのまま使える。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 位置 `i` のタスクを `y` に置き換えても `WellFormed` が保たれる条件（`wfcore_set_task` の前提）。 -/
structure TaskOk (p : repo_pool.RepoPool) (i : Nat) (hi : i < p.tasks.val.length) (y : task.Task) : Prop where
  key : y.key = p.tasks.val[i].key
  lease : y.active_lease = p.tasks.val[i].active_lease
  assigned : y.state = .Assigned ↔ p.tasks.val[i].state = .Assigned
  linked_sorted : SortedNodup (issuesN y.linked_issues)
  blocked_sorted : SortedNodup (issuesN y.blocked_by_issues)
  blocked_disj : (issuesN y.blocked_by_issues).Disjoint (issuesN y.linked_issues)
  unblocked : y.state = .Assigned → y.blocked_by_issues.val = []
  disj : ∀ k (hk : k < p.tasks.val.length), k ≠ i → isActive p.tasks.val[k].state = true →
    isActive y.state = true → (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN y.linked_issues)
  pr : ∀ k (hk : k < p.tasks.val.length), k ≠ i → isActive p.tasks.val[k].state = true →
    isActive y.state = true → ∀ n, y.pr_number = some n → p.tasks.val[k].pr_number ≠ some n

theorem taskOk_self {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Nat}
    (hi : i < p.tasks.val.length) : TaskOk p i hi p.tasks.val[i] := by
  have hm := List.getElem_mem hi
  have hd := List.pairwise_iff_getElem.mp h.issue_disjoint
  have hp := List.pairwise_iff_getElem.mp h.pr_unique
  refine ⟨rfl, rfl, Iff.rfl, h.linked_sorted _ hm, h.blocked_sorted _ hm, h.blocked_disj_linked _ hm,
    h.assigned_unblocked _ hm, ?_, ?_⟩
  · intro k hk hki hak hay
    rcases Nat.lt_or_gt_of_ne hki with hlt | hlt
    · exact hd k i hk hi hlt hak hay
    · exact (hd i k hi hk hlt hay hak).symm
  · intro k hk hki hak hay n hn hkn
    rcases Nat.lt_or_gt_of_ne hki with hlt | hlt
    · exact hp k i hk hi hlt hak hay n hkn hn
    · exact hp i k hi hk hlt hay hak n hn hkn

/-- `TaskOk` は核の 6 欄だけを読む。 -/
theorem taskOk_congr {p : repo_pool.RepoPool} {i : Nat} {hi : i < p.tasks.val.length} {y y' : task.Task}
    (hy : TaskOk p i hi y) (h1 : y'.key = y.key) (h2 : y'.active_lease = y.active_lease) (h3 : y'.state = y.state)
    (h4 : y'.linked_issues = y.linked_issues) (h5 : y'.blocked_by_issues = y.blocked_by_issues)
    (h6 : y'.pr_number = y.pr_number) : TaskOk p i hi y' := by
  obtain ⟨a, b, c, d, f, g, k, l, m⟩ := hy
  exact ⟨h1 ▸ a, h2 ▸ b, h3 ▸ c, h4 ▸ d, h5 ▸ f, h5 ▸ h4 ▸ g, h3 ▸ h5 ▸ k, h3 ▸ h4 ▸ l, h3 ▸ h6 ▸ m⟩

theorem wf_of_taskOk {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e) {i : Usize}
    {hi : i.val < p.tasks.val.length} {y : task.Task} (hy : TaskOk p i.val hi y) {q : repo_pool.RepoPool}
    (hqs : slotsCore q = slotsCore p) (hqm : q.max_workers = p.max_workers) :
    WellFormed { q with tasks := p.tasks.set i y } e := by
  rw [wellFormed_iff_core] at h ⊢
  have e1 : tasksCore { q with tasks := p.tasks.set i y } = (tasksCore p).set i.val (taskCore y) := by
    simp [tasksCore, alloc.vec.Vec.set_val_eq, List.map_set]
  have e2 : slotsCore { q with tasks := p.tasks.set i y } = slotsCore p := hqs
  rw [e1, e2, show ({ q with tasks := p.tasks.set i y } : repo_pool.RepoPool).max_workers = p.max_workers from hqm]
  have hi' : i.val < (tasksCore p).length := by simpa [tasksCore] using hi
  have hti : (tasksCore p)[i.val] = taskCore p.tasks.val[i.val] := by simp [tasksCore]
  refine wfcore_set_task h hi' ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_
  · rw [hti]; simp [taskCore, hy.key]
  · rw [hti]; simp [taskCore, hy.lease]
  · rw [hti]; simpa [taskCore] using hy.assigned
  · simpa [taskCore] using hy.linked_sorted
  · simpa [taskCore] using hy.blocked_sorted
  · simpa [taskCore] using hy.blocked_disj
  · intro ha; simpa [taskCore, issuesN_eq_nil] using hy.unblocked (by simpa [taskCore] using ha)
  · intro k hk hki ha hb
    simp only [tasksCore, List.getElem_map, taskCore] at ha hb ⊢
    exact hy.disj k (by simpa [tasksCore] using hk) hki ha hb
  · intro k hk hki ha hb n hn
    simp only [tasksCore, List.getElem_map, taskCore] at ha hb hn ⊢
    exact hy.pr k (by simpa [tasksCore] using hk) hki ha hb n hn

/-- 外部依存の抽出の結果：狭義昇順で、`linked` と交わらず、依存側の要素だけからなる。 -/
theorem filter_internal_blockers_ok {l b : Slice issue_number.IssueNumber} {out}
    (hx : issue_set.filter_internal_blockers l b = ok out) :
    SortedNodup (issuesN out) ∧ (∀ x ∈ issuesN out, x ∉ nv l.val) ∧ (∀ x ∈ issuesN out, x ∈ nv b.val) := by
  unfold issue_set.filter_internal_blockers at hx
  pstep hx as nl hnl
  pstep hx as nb hnb
  obtain ⟨hnls, hnlm⟩ := normalize_issue_list_ok _ hnl
  obtain ⟨hnbs, hnbm⟩ := normalize_issue_list_ok _ hnb
  have hf := filter_internal_blockers_loop_ok nl nb _ 0#usize hnls (by simp [nv]) hx
  rw [← nv_eq_issuesN, hf]
  refine ⟨sortedNodup_filter hnbs _, ?_, ?_⟩
  · intro x hx' hxl
    simp only [List.mem_filter, decide_eq_true_eq] at hx'
    apply hx'.2
    obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hxl
    exact List.mem_map.mpr ⟨y, (hnlm y).mpr hy, rfl⟩
  · intro x hx'
    simp only [List.mem_filter] at hx'
    obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx'.1
    exact List.mem_map.mpr ⟨y, (hnbm y).mp hy, rfl⟩

/-- `linked_issues` を整列済みの `nl` に置き換え、依存から `nl` の要素を除く更新。 -/
theorem taskOk_linked {p : repo_pool.RepoPool} {i : Nat} {hi : i < p.tasks.val.length} {y : task.Task}
    (hy : TaskOk p i hi y) {nl : alloc.vec.Vec issue_number.IssueNumber} (hnl : SortedNodup (issuesN nl))
    (hdis : ∀ k (hk : k < p.tasks.val.length), k ≠ i → isActive p.tasks.val[k].state = true →
      (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN nl))
    {pr : alloc.vec.Vec issue_number.IssueNumber}
    (hf : issue_set.filter_internal_blockers (alloc.vec.Vec.deref nl) (alloc.vec.Vec.deref y.blocked_by_issues)
      = ok pr) :
    TaskOk p i hi { { y with linked_issues := nl } with blocked_by_issues := pr } := by
  obtain ⟨hs, hd, hsub⟩ := filter_internal_blockers_ok hf
  refine ⟨hy.key, hy.lease, hy.assigned, hnl, hs, ?_, ?_, ?_, ?_⟩
  · intro x hx hxl
    exact hd x hx (by simpa [vec_deref_val, nv_eq_issuesN] using hxl)
  · intro ha
    have h0 := hy.unblocked ha
    rw [← issuesN_eq_nil, List.eq_nil_iff_forall_not_mem]
    intro x hx
    have := hsub x hx
    simp [vec_deref_val, nv, h0] at this
  · intro k hk hki ha _
    exact hdis k hk hki ha
  · exact hy.pr

/-- PR を `o` に置き換える更新（`o = some n` なら他のアクティブなタスクは `n` を持たない）。 -/
theorem taskOk_pr {p : repo_pool.RepoPool} {i : Nat} {hi : i < p.tasks.val.length} {y : task.Task}
    (hy : TaskOk p i hi y) {o : Option pr_number.PrNumber}
    (hpr : ∀ n, o = some n → ∀ k (hk : k < p.tasks.val.length), k ≠ i → isActive p.tasks.val[k].state = true →
      p.tasks.val[k].pr_number ≠ some n) :
    TaskOk p i hi { y with pr_number := o } :=
  ⟨hy.key, hy.lease, hy.assigned, hy.linked_sorted, hy.blocked_sorted, hy.blocked_disj, hy.unblocked, hy.disj,
    fun k hk hki ha _ n hn => hpr n hn k hk hki ha⟩

/-- `Assigned` でないタスクの依存を、`linked_issues` を除いた整列済みの列に置き換える更新。 -/
theorem taskOk_blocked {p : repo_pool.RepoPool} {i : Nat} {hi : i < p.tasks.val.length} {y : task.Task}
    (hy : TaskOk p i hi y) (hnA : y.state ≠ .Assigned) {b : Slice issue_number.IssueNumber}
    {nb : alloc.vec.Vec issue_number.IssueNumber}
    (hf : issue_set.filter_internal_blockers (alloc.vec.Vec.deref y.linked_issues) b = ok nb) :
    TaskOk p i hi { y with blocked_by_issues := nb } := by
  obtain ⟨hs, hd, -⟩ := filter_internal_blockers_ok hf
  refine ⟨hy.key, hy.lease, hy.assigned, hy.linked_sorted, hs, ?_, fun ha => absurd ha hnA, hy.disj, hy.pr⟩
  intro x hx hxl
  exact hd x hx (by simpa [vec_deref_val, nv_eq_issuesN] using hxl)

/-- `Assigned` でない状態どうしの遷移（アクティブ性を新たに得ない）。 -/
theorem taskOk_state {p : repo_pool.RepoPool} {i : Nat} {hi : i < p.tasks.val.length} {y : task.Task}
    (hy : TaskOk p i hi y) (hnA : y.state ≠ .Assigned) {st : task_state.TaskState} (hst : st ≠ .Assigned)
    (hact : isActive st = true → isActive y.state = true) : TaskOk p i hi { y with state := st } := by
  refine ⟨hy.key, hy.lease, ?_, hy.linked_sorted, hy.blocked_sorted, hy.blocked_disj, fun ha => absurd ha hst,
    fun k hk hki ha hb => hy.disj k hk hki ha (hact hb), fun k hk hki ha hb => hy.pr k hk hki ha (hact hb)⟩
  exact ⟨fun ha => absurd ha hst, fun ha => absurd (hy.assigned.mpr ha) hnA⟩

/-- 衝突検査が偽なら、無視位置以外のアクティブなタスクは `L` と Issue を共有しない。 -/
theorem issue_conflict_false_disj {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e)
    {L : Slice issue_number.IssueNumber} (hL : SortedNodup (nv L.val)) {ign : Option Usize}
    (hb : pool_queries.has_active_issue_conflict p L ign = ok false) :
    ∀ k (hk : k < p.tasks.val.length), ign.map (·.val) ≠ some k → isActive p.tasks.val[k].state = true →
      (issuesN p.tasks.val[k].linked_issues).Disjoint (nv L.val) := by
  unfold pool_queries.has_active_issue_conflict at hb
  pstep hb as em hem
  split at hb
  · rename_i hemp
    simp only [core.slice.Slice.is_empty, ok_eq_ok_iff] at hem
    subst hem
    have : L.val = [] := by simpa using hemp
    intro k _ _ _
    simp [nv, this]
  · exact fun k hk hign ha =>
      has_active_issue_conflict_loop_ok p L ign 0#usize hL (fun t ht => h.linked_sorted t ht) hb k hk (by simp)
        hign ha

/-- PR 衝突検査が偽なら、無視位置以外のアクティブなタスクはその PR を持たない。 -/
theorem pr_conflict_false_ne {p : repo_pool.RepoPool} {pr : pr_number.PrNumber} {ign : Option Usize}
    (hb : pool_queries.has_active_pr_conflict p pr ign = ok false) :
    ∀ k (hk : k < p.tasks.val.length), ign.map (·.val) ≠ some k → isActive p.tasks.val[k].state = true →
      p.tasks.val[k].pr_number ≠ some pr := by
  have hb' := spec_of_eq_ok (has_active_pr_conflict_spec p pr ign) hb
  intro k hk hign ha
  exact prConflictFrom_false pr _ _ 0 hb'.symm k hk (by simpa using hign) ha

theorem vec_set_self {α : Type} (v : alloc.vec.Vec α) (i : Usize) (hi : i.val < v.val.length) :
    v.set i v.val[i.val] = v := by
  have : (v.set i v.val[i.val]).val = v.val := by simp [alloc.vec.Vec.set_val_eq]
  exact alloc.vec.Vec.ext _ _ this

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

theorem vec_is_empty_false {α : Type} {v : alloc.vec.Vec α} {b : Bool} (hb : alloc.vec.Vec.is_empty v = ok b)
    (hne : ¬ b = true) : v.val ≠ [] := by
  unfold alloc.vec.Vec.is_empty at hb
  simp only [ok_eq_ok_iff] at hb
  subst hb
  intro h0
  simp [alloc.vec.Vec.length, h0] at hne

theorem vec_is_empty_true {α : Type} {v : alloc.vec.Vec α} {b : Bool} (hb : alloc.vec.Vec.is_empty v = ok b)
    (he : b = true) : v.val = [] := by
  unfold alloc.vec.Vec.is_empty at hb
  simp only [ok_eq_ok_iff] at hb
  subst hb
  simpa [alloc.vec.Vec.length] using he

/-- メタデータ更新（Webhook 時刻・観測順位・`linked_issues` と依存・親 Issue・PR・優先度）の保存。
`nl` と PR の衝突がないことは、呼び出し側（`apply_observation_to_existing`）が元のプールで検査済みである。 -/
theorem wf_update_existing_task_metadata {p p1 : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {i : Usize}
    {obs : github_observation.GitHubObservation} {nl : alloc.vec.Vec issue_number.IssueNumber} {out out1}
    (h : WellFormed p e)
    (hnl : nl.val ≠ [] → SortedNodup (issuesN nl) ∧ ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
      isActive p.tasks.val[k].state = true → (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN nl))
    (hpr : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
      isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n)
    (hx : merge_queue.update_existing_task_metadata p i obs nl out = ok (p1, out1)) : WellFormed p1 e := by
  unfold merge_queue.update_existing_task_metadata at hx
  pidx hx as hi
  pstep hx as b hb
  pstep hx as v hv
  obtain ⟨y0, rfl, hy0⟩ : ∃ y, v = p.tasks.set i y ∧ TaskOk p i.val hi y := by
    split at hv
    · pall hv
      subst hv
      exact ⟨_, rfl, taskOk_congr (taskOk_self h hi) rfl rfl rfl rfl rfl rfl⟩
    · simp only [ok_eq_ok_iff] at hv
      subst hv
      exact ⟨_, (vec_set_self _ _ hi).symm, taskOk_self h hi⟩
  pmut hx
  pstep hx as t2 ht2
  unfold merge_queue.record_observation_order at ht2
  simp only [ok_eq_ok_iff] at ht2
  subst ht2
  pstep hx as b1 hb1
  pstep hx as v1 hv1
  obtain ⟨y1, rfl, hy1⟩ : ∃ y, v1 = p.tasks.set i y ∧ TaskOk p i.val hi y := by
    split at hv1
    · simp only [ok_eq_ok_iff] at hv1
      subst hv1
      exact ⟨_, rfl, taskOk_congr hy0 rfl rfl rfl rfl rfl rfl⟩
    · rename_i hne
      obtain ⟨hs, hd⟩ := hnl (vec_is_empty_false hb1 hne)
      pmut hv1
      pidx hv1 as hi4
      pstep hv1 as pr hpr'
      pmut hv1
      simp only [ok_eq_ok_iff] at hv1
      subst hv1
      exact ⟨_, rfl, taskOk_congr (taskOk_linked (taskOk_congr hy0 rfl rfl rfl rfl rfl rfl) hs hd hpr') rfl rfl rfl rfl rfl rfl⟩
  pstep hx as v2 hv2
  obtain ⟨y2, rfl, hy2⟩ : ∃ y, v2 = p.tasks.set i y ∧ TaskOk p i.val hi y := by
    split at hv2
    · pmut hv2
      simp only [ok_eq_ok_iff] at hv2
      subst hv2
      exact ⟨_, rfl, taskOk_congr hy1 rfl rfl rfl rfl rfl rfl⟩
    · simp only [ok_eq_ok_iff] at hv2
      subst hv2
      exact ⟨_, rfl, hy1⟩
  pstep hx as ⟨v3, o1⟩ hv3
  obtain ⟨y3, rfl, hy3⟩ : ∃ y, v3 = p.tasks.set i y ∧ TaskOk p i.val hi y := by
    split at hv3
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv3
      obtain ⟨rfl, -⟩ := hv3
      exact ⟨_, rfl, hy2⟩
    · rename_i pr heq
      pidx hv3 as hi3
      pstep hv3 as b3 hb3
      pstep hv3 as ⟨v4, o2⟩ hv4
      obtain ⟨y4, rfl, hy4⟩ : ∃ y, v4 = p.tasks.set i y ∧ TaskOk p i.val hi y := by
        split at hv4
        · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv4
          obtain ⟨rfl, -⟩ := hv4
          exact ⟨_, rfl, hy2⟩
        · pmut hv4
          pstep hv4 as o3 ho3
          simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv4
          obtain ⟨rfl, -⟩ := hv4
          exact ⟨_, rfl, taskOk_pr hy2 hpr⟩
      pmut hv3
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hv3
      obtain ⟨rfl, -⟩ := hv3
      exact ⟨_, rfl, taskOk_congr hy4 rfl rfl rfl rfl rfl rfl⟩
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, -⟩ := hx
    exact wf_of_taskOk (q := p) h hy3 rfl rfl
  · pidx hx as hi5
    pstep hx as b3 hb3
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨rfl, -⟩ := hx
      exact wf_of_taskOk (q := p) h hy3 rfl rfl
    · pstep hx as b4 hb4
      split at hx
      · pmut hx
        pidx hx as hi6
        pstep hx as pt hpt
        pstep hx as o2 ho2
        pstep hx as pool1 hp1
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨rfl, -⟩ := hx
        apply CoreEq.wf (promote_local_recovery_to_global_core _ _ hp1)
        refine wf_of_taskOk (q := p) (hi := hi) h ?_ rfl rfl
        exact taskOk_congr hy3 rfl rfl rfl rfl rfl rfl
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨rfl, -⟩ := hx
        exact wf_of_taskOk (q := p) h hy3 rfl rfl

set_option maxHeartbeats 2000000 in
/-- 依存同期：`Assigned` / `Completed` 以外のタスクの依存を観測のスナップショットへ置き換え、`Blocked` ↔ `Queued` を
切り替える。 -/
theorem wf_sync_task_blocked_state {p p1 : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {i : Usize}
    {obs : github_observation.GitHubObservation} {out out1} (h : WellFormed p e)
    (hx : merge_queue.sync_task_blocked_state p i obs out = ok (p1, out1)) : WellFormed p1 e := by
  unfold merge_queue.sync_task_blocked_state at hx
  pidx hx as hi
  pstep hx as b hb
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, -⟩ := hx
    exact h
  rename_i hbf
  have hnA : p.tasks.val[i.val].state ≠ .Assigned := by
    intro hA
    rw [hA] at hb
    simp only [ok_eq_ok_iff] at hb
    subst hb
    exact hbf rfl
  have hact : isActive p.tasks.val[i.val].state = true := by
    cases hs : p.tasks.val[i.val].state <;> rw [hs] at hb <;> simp only [ok_eq_ok_iff] at hb <;> subst hb <;>
      simp_all [isActive]
  pstep hx as nb hnb
  have hy := taskOk_blocked (taskOk_self h hi) hnA hnb
  pmut hx
  pidx hx as hi2
  pstep hx as b1 hb1
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨rfl, -⟩ := hx;
       exact wf_of_taskOk (q := p) h hy rfl rfl)
    | (pmut hx; pstep hx as p2 hp2; pstep hx as o2 ho2; simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx;
       obtain ⟨rfl, -⟩ := hx;
       exact CoreEq.wf (requeue_runnable_task_core _ _ hp2)
         (wf_of_taskOk (q := p) h (taskOk_state hy hnA (by decide) (fun _ => hact)) rfl rfl))
    | (pmut hx; pstep hx as g hg; pstep hx as o2 ho2; simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx;
       obtain ⟨rfl, -⟩ := hx;
       exact wf_of_taskOk (q := { p with global_queue := g }) h (taskOk_state hy hnA (by decide) (fun _ => hact))
         rfl rfl)
    | (split at hx)
    | (pstep hx as xx hxx))

/-- 観測の主状態の適用（検証・Merge Queue 投入・マージ・脱落）。各分岐は #21 の遷移補題に帰着する。 -/
theorem wf_apply_observed_state {p p1 : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {i : Usize}
    {obs : github_observation.GitHubObservation} {rp g now out r out1} (h : WellFormed p e)
    (hx : merge_queue.apply_observed_state p i obs rp g now out = ok (r, p1, out1)) : WellFormed p1 e := by
  unfold merge_queue.apply_observed_state at hx
  pidx hx as hi
  split at hx
  · pstep hx as b hb
    split at hx
    · pstep hx as ⟨r0, q1⟩ hq1
      have w := wf_verify_merged_issue_closures h hq1
      pstep hx as cf hcf
      cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact w)
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, -⟩ := hx
      exact h
  · pstep hx as ⟨b0, q1, o1⟩ hq1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, -⟩ := hx
    exact wf_transition_task_to_merge_queue h hi hq1
  · pstep hx as b hb
    split at hx
    · pstep hx as ⟨r0, q1⟩ hq1
      have w := wf_verify_merged_issue_closures h hq1
      pstep hx as cf hcf
      cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact w)
    · pstep hx as ⟨q1, o1⟩ hq1
      have w1 := wf_transition_task_to_merged h hi hq1
      pidx hx as hi1
      pstep hx as b1 hb1
      split at hx
      · pstep hx as ⟨r0, q2⟩ hq2
        have w2 := wf_verify_merged_issue_closures w1 hq2
        pstep hx as cf hcf
        cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl, -⟩ := hx; exact w2)
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, -⟩ := hx
        exact w1
  · pstep hx as b hb
    split at hx
    · rename_i hbt
      have hst : p.tasks.val[i.val].state = .InMergeQueue := by
        rw [taskState_eq_eq, ok_eq_ok_iff] at hb
        subst hb
        simpa using hbt
      split at hx
      · pfinish hx
        obtain ⟨-, rfl, -⟩ := hx
        exact h
      · pstep hx as ⟨q1, o1⟩ hq1
        simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        obtain ⟨-, rfl, -⟩ := hx
        exact wf_apply_ejection_to_task h hi hst hq1
    · pfinish hx
      obtain ⟨-, rfl, -⟩ := hx
      exact h

/-- 衝突検査を通過した後の既存タスクへの観測の後半（メタデータ更新 → 依存同期 → 主状態の適用 → 依存同期）。
抽出コード `apply_observation_to_existing` の 4 分岐に共通する部分を、そのまま書き写したもの。 -/
def obsTail (pool : repo_pool.RepoPool) (task_idx : Usize) (obs : github_observation.GitHubObservation)
    (norm_linked : alloc.vec.Vec issue_number.IssueNumber) (rp : retry_policy.RetryPolicy)
    (g : duration_secs.DurationSecs) (now : timestamp_secs.TimestampSecs) :
    Result ((core.result.Result transition_outcome.TransitionOutcome domain_error.DomainError) ×
      repo_pool.RepoPool) := do
  let outcome ← transition_outcome.TransitionOutcome.empty
  let (pool1, outcome1) ← merge_queue.update_existing_task_metadata pool task_idx obs norm_linked outcome
  let (pool2, outcome2) ← merge_queue.sync_task_blocked_state pool1 task_idx obs outcome1
  let (r, pool3, outcome3) ← merge_queue.apply_observed_state pool2 task_idx obs rp g now outcome2
  let cf ← core.result.Result.Insts.CoreOpsTry.branch r
  match cf with
  | core.ops.control_flow.ControlFlow.Continue _ =>
    let (pool4, outcome4) ← merge_queue.sync_task_blocked_state pool3 task_idx obs outcome3
    ok (core.result.Result.Ok outcome4, pool4)
  | core.ops.control_flow.ControlFlow.Break residual =>
    let r1 ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
      transition_outcome.TransitionOutcome (core.convert.FromSame domain_error.DomainError) residual
    ok (r1, pool3)

/-- 観測の後半の保存：`Continue` なら最後の依存同期の後、`Break` なら主状態の適用の後のプールが `WellFormed`。 -/
theorem wf_obs_tail {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {i : Usize}
    {obs : github_observation.GitHubObservation} {nl : alloc.vec.Vec issue_number.IssueNumber} {rp g now r}
    (h : WellFormed p e)
    (hnlf : nl.val ≠ [] → SortedNodup (issuesN nl) ∧ ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
      isActive p.tasks.val[k].state = true → (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN nl))
    (hprf : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
      isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n)
    (hx : obsTail p i obs nl rp g now = ok (r, p')) : WellFormed p' e := by
  unfold obsTail at hx
  pstep hx as out0 hout0
  pstep hx as ⟨p1, o1⟩ h1
  have w1 := wf_update_existing_task_metadata h hnlf hprf h1
  pstep hx as ⟨p2, o2⟩ h2
  have w2 := wf_sync_task_blocked_state w1 h2
  pstep hx as ⟨r3, p3, o3⟩ h3
  have w3 := wf_apply_observed_state w2 h3
  pstep hx as cf hcf
  cases cf with
  | Continue v =>
    simp only at hx
    pstep hx as ⟨p4, o4⟩ h4
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    rw [← hx.2]
    exact wf_sync_task_blocked_state w3 h4
  | Break v =>
    simp only at hx
    pfinish hx
    rw [← hx.2]
    exact w3

set_option maxHeartbeats 1000000 in
theorem wf_apply_observation_to_existing {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {i : Usize}
    {obs : github_observation.GitHubObservation} {rp g now r} (h : WellFormed p e)
    (hx : merge_queue.apply_observation_to_existing p i obs rp g now = ok (r, p')) : WellFormed p' e := by
  unfold merge_queue.apply_observation_to_existing at hx
  pidx hx as hi
  pstep hx as b hb
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact h
  pstep hx as b1 hb1
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact h
  pstep hx as b2 hb2
  split at hx
  · pfinish hx; obtain ⟨-, rfl⟩ := hx; exact h
  pstep hx as b3 hb3
  pstep hx as nl hnl
  have hnls : nl.val ≠ [] → SortedNodup (issuesN nl) := by
    split at hnl
    · simp only [ok_eq_ok_iff] at hnl
      subst hnl
      intro hne
      simp at hne
    · intro _
      simpa [nv_eq_issuesN] using (normalize_issue_list_ok _ hnl).1
  pstep hx as b4 hb4
  split at hx
  · rename_i he
    have hnl0 := vec_is_empty_true hb4 he
    have hnlf : nl.val ≠ [] → SortedNodup (issuesN nl) ∧ ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
        isActive p.tasks.val[k].state = true → (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN nl) :=
      fun hne => absurd hnl0 hne
    split at hx
    · rename_i hpn
      have hprf : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
          isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n := by
        intro n hn; rw [hpn] at hn; cases hn
      exact wf_obs_tail h hnlf hprf hx
    · rename_i pr hpn
      pstep hx as b5 hb5
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact h
      rename_i hb5f
      have hb5' : b5 = false := by simpa using hb5f
      subst hb5'
      have hprf : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
          isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n := by
        intro n hn k hk hki ha
        rw [hpn, Option.some.injEq] at hn
        subst hn
        exact pr_conflict_false_ne hb5 k hk (by simpa using fun e => hki e.symm) ha
      exact wf_obs_tail h hnlf hprf hx
  · rename_i hne
    have hne' := vec_is_empty_false hb4 hne
    pstep hx as b5 hb5
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact h
    rename_i hb5f
    have hb5' : b5 = false := by simpa using hb5f
    subst hb5'
    have hdis := issue_conflict_false_disj h (by simpa [vec_deref_val, nv_eq_issuesN] using hnls hne') hb5
    have hnlf : nl.val ≠ [] → SortedNodup (issuesN nl) ∧ ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
        isActive p.tasks.val[k].state = true → (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN nl) :=
      fun hne => ⟨hnls hne, fun k hk hki ha => by
        simpa [vec_deref_val, nv_eq_issuesN] using hdis k hk (by simpa using fun e => hki e.symm) ha⟩
    split at hx
    · rename_i hpn
      have hprf : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
          isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n := by
        intro n hn; rw [hpn] at hn; cases hn
      exact wf_obs_tail h hnlf hprf hx
    · rename_i pr hpn
      pstep hx as b6 hb6
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact h
      rename_i hb6f
      have hb6' : b6 = false := by simpa using hb6f
      subst hb6'
      have hprf : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length), k ≠ i.val →
          isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n := by
        intro n hn k hk hki ha
        rw [hpn, Option.some.injEq] at hn
        subst hn
        exact pr_conflict_false_ne hb6 k hk (by simpa using fun e => hki e.symm) ha
      exact wf_obs_tail h hnlf hprf hx

/-- 観測による新規作成：`Task::new` の結果に PR と観測時刻を載せて末尾に追加する。 -/
theorem wf_observation_push {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (h : WellFormed p e)
    {t y : task.Task} {o : Option pr_number.PrNumber} (hc : taskCore y = { taskCore t with pr := o })
    (hnew : ∀ t' ∈ p.tasks.val, t'.key ≠ t.key) (hl : t.active_lease = none)
    (hst : t.state = .Queued ∨ t.state = .Blocked) (hls : SortedNodup (issuesN t.linked_issues))
    (hbs : SortedNodup (issuesN t.blocked_by_issues))
    (hbd : (issuesN t.blocked_by_issues).Disjoint (issuesN t.linked_issues))
    (hdis : ∀ k (hk : k < p.tasks.val.length), isActive p.tasks.val[k].state = true →
      (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN t.linked_issues))
    (hpr : ∀ n, o = some n → ∀ k (hk : k < p.tasks.val.length), isActive p.tasks.val[k].state = true →
      p.tasks.val[k].pr_number ≠ some n)
    {v : alloc.vec.Vec task.Task} (hv : alloc.vec.Vec.push p.tasks y = ok v)
    (gq : global_priority_queue.GlobalPriorityQueue) :
    WellFormed { p with global_queue := gq, tasks := v } e := by
  rw [wellFormed_iff_core] at h ⊢
  have e1 : tasksCore { p with global_queue := gq, tasks := v } = tasksCore p ++ [taskCore y] := by
    simp [tasksCore, vec_push_eq_ok hv]
  have e2 : slotsCore { p with global_queue := gq, tasks := v } = slotsCore p := rfl
  rw [e1, e2, hc]
  refine wfcore_push h _ ?_ (by simp [taskCore, hl]) ?_ (by simpa [taskCore] using hls)
    (by simpa [taskCore] using hbs) (by simpa [taskCore] using hbd) ?_ ?_
  · intro t' ht'
    obtain ⟨t0, ht0, rfl⟩ := List.mem_map.mp ht'
    simpa [taskCore] using hnew t0 ht0
  · rcases hst with hs | hs <;> simp [taskCore, hs]
  · intro t' ht' ha _
    obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.mp ht'
    simp only [tasksCore, List.getElem_map] at ha ⊢
    simpa [taskCore] using hdis j (by simpa [tasksCore] using hj) (by simpa [taskCore] using ha)
  · intro t' ht' ha _ n hn hy
    obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.mp ht'
    simp only [tasksCore, List.getElem_map, taskCore] at ha hn hy
    exact hpr n hy j (by simpa [tasksCore] using hj) ha hn

theorem has_duplicate_task_key_false {p : repo_pool.RepoPool} {k : task_key.TaskKey} {b : Bool}
    (hb : pool_queries.has_duplicate_task_key p k = ok b) (hbf : ¬ b = true) : ∀ t ∈ p.tasks.val, t.key ≠ k := by
  unfold pool_queries.has_duplicate_task_key at hb
  pstep hb as o ho
  have ho' := spec_of_eq_ok (find_task_index_spec p k) ho
  cases o with
  | none => exact findKey_none (by simpa using ho'.symm)
  | some _ => simp only [ok_eq_ok_iff] at hb; subst hb; simp at hbf

set_option maxHeartbeats 1000000 in
theorem wf_apply_github_observation {p p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} {k obs rp g now r}
    (h : WellFormed p e) (hx : merge_queue.apply_github_observation p k obs rp g now = ok (r, p')) :
    WellFormed p' e := by
  unfold merge_queue.apply_github_observation at hx
  split at hx
  · pstep hx as b hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact h
    rename_i hdf
    have hnew := has_duplicate_task_key_false hb hdf
    pstep hx as ⟨o, bp⟩ hobp
    pstep hx as t ht
    obtain ⟨htk, hls, -, hbs, hbd, hln, hpn, hst⟩ := task_new_ok ht
    pstep hx as b1 hb1
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact h
    rename_i hb1f
    have hb1' : b1 = false := by simpa using hb1f
    subst hb1'
    have hdis := issue_conflict_false_disj h (by simpa [vec_deref_val, nv_eq_issuesN] using hls) hb1
    have hdis' : ∀ k (hk : k < p.tasks.val.length), isActive p.tasks.val[k].state = true →
        (issuesN p.tasks.val[k].linked_issues).Disjoint (issuesN t.linked_issues) := fun k hk ha => by
      simpa [vec_deref_val, nv_eq_issuesN] using hdis k hk (by simp) ha
    have hnew' : ∀ t' ∈ p.tasks.val, t'.key ≠ t.key := by rw [htk]; exact hnew
    split at hx
    · rename_i hpn'
      have hprf : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length),
          isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n := by
        intro n hn; rw [hpn'] at hn; cases hn
      pstep hx as ⟨oghs, b2⟩ hob
      pstep hx as t1 ht1
      pstep hx as b3 hb3
      pstep hx as t2 ht2
      have hc : taskCore t2 = { taskCore t with pr := obs.pr_number } := by
        have e1 : taskCore t1 = taskCore t := by
          split at ht1
          · simp only [ok_eq_ok_iff] at ht1; subst ht1; rfl
          · unfold merge_queue.record_observation_order at ht1
            simp only [ok_eq_ok_iff] at ht1; subst ht1; rfl
        have e2 : taskCore t2 = taskCore t1 := by
          split at ht2 <;> (simp only [ok_eq_ok_iff] at ht2; subst ht2; rfl)
        rw [e2, e1, hpn']
        simp [taskCore, hpn]
      pstep hx as v hv
      have hw := wf_observation_push h hc hnew' hln hst hls hbs hbd hdis' hprf hv
      repeat' (first
        | (pstep hx as ⟨rr, q1, o3⟩ hq1; pstep hx as cf hcf;
           cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl⟩ := hx; exact wf_apply_observed_state (hw _) hq1))
        | (pstep hx as xx hxx))
    · rename_i pr hpn'
      pstep hx as b2 hb2
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact h
      rename_i hb2f
      have hb2' : b2 = false := by simpa using hb2f
      subst hb2'
      have hprf : ∀ n, obs.pr_number = some n → ∀ k (hk : k < p.tasks.val.length),
          isActive p.tasks.val[k].state = true → p.tasks.val[k].pr_number ≠ some n := by
        intro n hn k hk ha
        rw [hpn', Option.some.injEq] at hn
        subst hn
        exact pr_conflict_false_ne hb2 k hk (by simp) ha
      pstep hx as ⟨oghs, b3⟩ hob
      pstep hx as t1 ht1
      pstep hx as b4 hb4
      pstep hx as t2 ht2
      have hc : taskCore t2 = { taskCore t with pr := obs.pr_number } := by
        have e1 : taskCore t1 = { taskCore t with pr := obs.pr_number } := by
          split at ht1
          · simp only [ok_eq_ok_iff] at ht1; subst ht1; simp [taskCore]
          · unfold merge_queue.record_observation_order at ht1
            simp only [ok_eq_ok_iff] at ht1; subst ht1; simp [taskCore]
        have e2 : taskCore t2 = taskCore t1 := by
          split at ht2 <;> (simp only [ok_eq_ok_iff] at ht2; subst ht2; rfl)
        rw [e2, e1]
      pstep hx as v hv
      have hw := wf_observation_push h hc hnew' hln hst hls hbs hbd hdis' hprf hv
      repeat' (first
        | (pstep hx as ⟨rr, q1, o3⟩ hq1; pstep hx as cf hcf;
           cases cf <;> (simp only at hx; pfinish hx; obtain ⟨-, rfl⟩ := hx; exact wf_apply_observed_state (hw _) hq1))
        | (pstep hx as xx hxx))
  · pstep hx as o ho
    cases o with
    | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl⟩ := hx; exact h
    | some idx => simp only at hx; exact wf_apply_observation_to_existing h hx

end WorkstealDomainProofs

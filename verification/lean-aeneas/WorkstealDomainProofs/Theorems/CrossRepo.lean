import WorkstealDomainProofs.Scheduler.WellFormed

/-! 定理 2 (ii)：他リポジトリのワーカーは越境割当されない（`REQ-WS-005`、`REQ-WS-006`）。

`SchedulerState::add_pool` はプール間の `WorkerKey` 重複を `DuplicateWorkerKey` で拒否し、
`SchedulerState::register_worker` は全プールで重複を検査してから登録する。これにより `SchedulerWellFormed`
（各プールの `WellFormed` と、プール間のワーカーキーの素性）が到達可能な状態で保たれ、あるプールのリースの
ワーカーは他のどのプールのスロットにも現れない。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem schedulerWellFormed_new {hb : global_host_budget.GlobalHostBudget} {e : fencing_epoch.FencingEpoch}
    {σ : scheduler_state.SchedulerState} (hx : scheduler_state.SchedulerState.new hb e = ok σ) :
    SchedulerWellFormed σ := by
  unfold scheduler_state.SchedulerState.new at hx
  simp only [ok_eq_ok_iff] at hx
  subst hx
  exact ⟨by simp, by simp, by simp⟩

/-- 位置 `i` の要素を、ワーカーキーが元の部分集合になる値で置き換えても、プール間の素性は保たれる。 -/
theorem cross_set_sub {l : List repo_pool.RepoPool}
    (hp : l.Pairwise fun a b => (wks a).Disjoint (wks b)) {i : Nat} {x : repo_pool.RepoPool}
    (hsub : ∀ hi : i < l.length, ∀ w ∈ wks x, w ∈ wks l[i]) :
    (l.set i x).Pairwise fun a b => (wks a).Disjoint (wks b) := by
  refine pairwise_set_of hp ?_ ?_
  · intro k hk hi _ hP w hw1 hw2
    exact hP (hsub hi w hw1) hw2
  · intro k hk hi _ hP w hw1 hw2
    exact hP hw1 (hsub hi w hw2)

/-- 位置 `i` の要素に、どのプールにもないワーカーキー `w` を 1 つ足しても、プール間の素性は保たれる。 -/
theorem cross_set_add {l : List repo_pool.RepoPool}
    (hp : l.Pairwise fun a b => (wks a).Disjoint (wks b)) {i : Nat} {x : repo_pool.RepoPool}
    {w : worker_key.WorkerKey} (hw : ∀ q ∈ l, w ∉ wks q)
    (hsub : ∀ hi : i < l.length, ∀ v ∈ wks x, v ∈ wks l[i] ∨ v = w) :
    (l.set i x).Pairwise fun a b => (wks a).Disjoint (wks b) := by
  refine pairwise_set_of hp ?_ ?_
  · intro k hk hi _ hP v hv1 hv2
    rcases hsub hi v hv1 with h1 | rfl
    · exact hP h1 hv2
    · exact hw _ (List.getElem_mem hk) hv2
  · intro k hk hi _ hP v hv1 hv2
    rcases hsub hi v hv2 with h1 | rfl
    · exact hP hv1 h1
    · exact hw _ (List.getElem_mem hk) hv1

theorem schedulerWellFormed_pool {σ : scheduler_state.SchedulerState} (h : SchedulerWellFormed σ) {i : Usize}
    (hi : i.val < σ.pools.val.length) {p' : repo_pool.RepoPool} {e' : fencing_epoch.FencingEpoch}
    (hps : PoolStep σ.pools.val[i.val] σ.next_epoch p' e') :
    SchedulerWellFormed { σ with pools := σ.pools.set i p', next_epoch := e' } := by
  have hs := poolStep_step hps
  obtain ⟨hn, hrk⟩ := poolStep_keys hps
  have hwi := h.pools_wf _ (List.getElem_mem hi)
  have hle := step_epoch_le hwi hs
  refine ⟨?_, ?_, ?_⟩
  · intro q hq
    simp only [alloc.vec.Vec.set_val_eq] at hq
    rcases mem_set_cases hq with rfl | ⟨k, hk, _, rfl⟩
    · exact wellFormed_step hwi hs
    · exact wellFormed_mono_epoch (h.pools_wf _ (List.getElem_mem hk)) hle
  · simp only [alloc.vec.Vec.set_val_eq]
    exact cross_set_sub h.cross (fun _ => hn)
  · simp only [alloc.vec.Vec.set_val_eq]
    rw [map_set_of_eq _ _ _ _ (fun _ => hrk)]
    exact h.repo_keys_nodup

/-- `RepoPool::register_worker` の結果：スロット列は変わらないか、`w` のスロットが末尾に 1 つ増える。 -/
theorem register_worker_wks {p p' : repo_pool.RepoPool} {w : worker_key.WorkerKey} {r}
    (hx : repo_pool.RepoPool.register_worker p w = ok (r, p')) : ∀ v ∈ wks p', v ∈ wks p ∨ v = w := by
  unfold repo_pool.RepoPool.register_worker at hx
  dsimp only at hx
  pstep hx as cap hcap
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    rw [← hx.2]
    exact fun v hv => Or.inl hv
  · pstep hx as ⟨r0, v⟩ hl
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    rcases register_worker_loop_ok p.slots w 0#usize hl with rfl | ⟨-, ld, hv⟩
    · exact fun v hv => Or.inl hv
    · intro x hxw
      simp only [wks, wkl, hv, List.map_append, List.mem_append, List.map_cons, List.map_nil,
        List.mem_singleton] at hxw
      rcases hxw with h1 | h1
      · exact Or.inl h1
      · exact Or.inr h1

/-- `RepoPool::register_worker` はリポジトリキーを変えない。 -/
theorem register_worker_rk {p p' : repo_pool.RepoPool} {w : worker_key.WorkerKey} {r}
    (hx : repo_pool.RepoPool.register_worker p w = ok (r, p')) : p'.repo_key = p.repo_key := by
  unfold repo_pool.RepoPool.register_worker at hx
  dsimp only at hx
  pstep hx as cap hcap
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    rw [← hx.2]
  · pstep hx as ⟨r0, v⟩ hl
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    rfl

theorem schedulerWellFormed_register_worker {σ σ' : scheduler_state.SchedulerState} {rk w r}
    (h : SchedulerWellFormed σ) (hx : scheduler_state.SchedulerState.register_worker σ rk w = ok (r, σ')) :
    SchedulerWellFormed σ' := by
  unfold scheduler_state.SchedulerState.register_worker at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    simp only at hx
    pstep hx as b hb
    have hb' := spec_of_eq_ok (has_worker_key_spec σ w) hb
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
    rename_i hbf
    have hnot : ∀ q ∈ σ.pools.val, w ∉ wks q := by
      intro q hq hw
      apply hbf
      rw [hb']
      exact anyHasW_iff.mpr ⟨q, hq, hw⟩
    pmut hx
    pstep hx as ⟨r1, rp1⟩ hreg
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    rename_i hidx
    refine ⟨?_, ?_, ?_⟩
    · intro q hq
      simp only [alloc.vec.Vec.set_val_eq] at hq
      rcases mem_set_cases hq with rfl | ⟨k, hk, _, rfl⟩
      · exact wf_register_worker (h.pools_wf _ (List.getElem_mem hidx)) hreg
      · exact h.pools_wf _ (List.getElem_mem hk)
    · simp only [alloc.vec.Vec.set_val_eq]
      exact cross_set_add h.cross hnot (fun _ => register_worker_wks hreg)
    · simp only [alloc.vec.Vec.set_val_eq]
      rw [map_set_of_eq _ _ _ _ (fun _ => register_worker_rk hreg)]
      exact h.repo_keys_nodup

theorem schedulerWellFormed_add_pool {σ σ' : scheduler_state.SchedulerState} {p : repo_pool.RepoPool} {r}
    (h : SchedulerWellFormed σ) (hp : WellFormed p σ.next_epoch)
    (hx : scheduler_state.SchedulerState.add_pool σ p = ok (r, σ')) : SchedulerWellFormed σ' := by
  unfold scheduler_state.SchedulerState.add_pool at hx
  pstep hx as ⟨v, ghb, gb, fe, pool1, dup⟩ hx0
  have hx0' := spec_of_eq_ok (add_pool_loop0_spec σ p 0#usize false) hx0
  simp only [Prod.mk.injEq] at hx0'
  obtain ⟨hv, hg, hgb, hfe, hpp, hdp⟩ := hx0'
  subst hv hg hgb hfe hdp
  subst pool1
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  rename_i hnd
  have hfresh : ∀ q ∈ σ.pools.val, q.repo_key ≠ p.repo_key := by
    intro q hq hqk
    apply hnd
    simp only [Bool.false_or, List.any_eq_true, decide_eq_true_eq]
    exact ⟨q, by simpa using hq, hqk⟩
  pstep hx as b1 hb1
  have hb1' := spec_of_eq_ok (shares_worker_key_spec _ p) hb1
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  rename_i hbf
  pstep hx as ⟨r1, v1⟩ hl
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  rcases add_pool_loop1_ok _ _ _ _ hl with rfl | hv
  · exact h
  · have hdis : ∀ q ∈ σ.pools.val, (wks q).Disjoint (wks p) := by
      intro q hq w hw1 hw2
      apply hbf
      rw [hb1']
      simp only [List.any_eq_true]
      obtain ⟨s, hs, rfl⟩ := List.mem_map.mp hw2
      exact ⟨s, hs, anyHasW_iff.mpr ⟨q, hq, hw1⟩⟩
    refine ⟨?_, ?_, ?_⟩
    · intro q hq
      simp only [hv, List.mem_append, List.mem_singleton] at hq
      rcases hq with hq | rfl
      · exact h.pools_wf q hq
      · exact hp
    · simp only [hv]
      rw [List.pairwise_append]
      refine ⟨h.cross, List.pairwise_singleton _ _, ?_⟩
      intro a ha b hb
      simp only [List.mem_singleton] at hb
      subst hb
      exact hdis a ha
    · simp only [hv, List.map_append, List.map_cons, List.map_nil]
      rw [List.nodup_append]
      refine ⟨h.repo_keys_nodup, List.nodup_singleton _, ?_⟩
      intro a ha b hb
      simp only [List.mem_singleton] at hb
      subst hb
      obtain ⟨q, hq, rfl⟩ := List.mem_map.mp ha
      exact hfresh q hq

theorem schedulerWellFormed_step {σ σ' : scheduler_state.SchedulerState} (h : SchedulerWellFormed σ)
    (hs : SchedStep σ σ') : SchedulerWellFormed σ' := by
  cases hs with
  | add_pool hx hp => exact schedulerWellFormed_add_pool h hp hx
  | set_global_paused hx =>
    unfold scheduler_state.SchedulerState.set_global_paused at hx
    simp only [ok_eq_ok_iff] at hx
    subst hx
    exact ⟨h.pools_wf, h.cross, h.repo_keys_nodup⟩
  | register_worker hx => exact schedulerWellFormed_register_worker h hx
  | pool hi hs => exact schedulerWellFormed_pool h hi hs

/-- 到達可能な `SchedulerState` はすべて `SchedulerWellFormed` を満たす。 -/
theorem schedReachable_wellFormed {σ : scheduler_state.SchedulerState} (hr : SchedReachable σ) :
    SchedulerWellFormed σ := by
  induction hr with
  | init hx => exact schedulerWellFormed_new hx
  | step _ hs ih => exact schedulerWellFormed_step ih hs

/-- 定理 2 (ii)：あるプールの有効リースのワーカーは、他のどのプールのスロットにも現れない。 -/
theorem no_cross_repo_assignment {σ : scheduler_state.SchedulerState} (h : SchedulerWellFormed σ) {i j : Nat}
    (hi : i < σ.pools.val.length) (hj : j < σ.pools.val.length) (hij : i ≠ j) :
    ∀ t ∈ σ.pools.val[i].tasks.val, ∀ l, t.active_lease = some l →
      ∀ s ∈ σ.pools.val[j].slots.val, s.worker_key ≠ l.worker_key := by
  intro t ht l hl s hs hsw
  obtain ⟨-, s0, hs0, hw0, -⟩ := (h.pools_wf _ (List.getElem_mem hi)).lease_to_slot t ht l hl
  have hin : l.worker_key ∈ wks σ.pools.val[i] := List.mem_map.mpr ⟨s0, hs0, hw0⟩
  have hjn : l.worker_key ∈ wks σ.pools.val[j] := List.mem_map.mpr ⟨s, hs, hsw⟩
  have hp := List.pairwise_iff_getElem.mp h.cross
  rcases Nat.lt_or_gt_of_ne hij with hlt | hlt
  · exact hp i j hi hj hlt hin hjn
  · exact hp j i hj hi hlt hjn hin

/-- 定理 2 (ii)（到達可能状態）。 -/
theorem no_cross_repo_assignment_reachable {σ : scheduler_state.SchedulerState} (hr : SchedReachable σ) {i j : Nat}
    (hi : i < σ.pools.val.length) (hj : j < σ.pools.val.length) (hij : i ≠ j) :
    ∀ t ∈ σ.pools.val[i].tasks.val, ∀ l, t.active_lease = some l →
      ∀ s ∈ σ.pools.val[j].slots.val, s.worker_key ≠ l.worker_key :=
  no_cross_repo_assignment (schedReachable_wellFormed hr) hi hj hij

/-- 拒否（全正当性）：取り込むプールのワーカーが既存のプールに登録済みなら、`add_pool` は必ず
`Err DuplicateWorkerKey` を返し、状態を変えない（`RepoKey` は重複しないとする）。 -/
theorem add_pool_rejects_cross_pool_worker (σ : scheduler_state.SchedulerState) (p : repo_pool.RepoPool)
    (hrk : ∀ q ∈ σ.pools.val, q.repo_key ≠ p.repo_key)
    (hdup : ∃ s ∈ p.slots.val, s.worker_key ∈ allWorkerKeys σ) :
    scheduler_state.SchedulerState.add_pool σ p ⦃ r σ' => r = .Err .DuplicateWorkerKey ∧ σ' = σ ⦄ := by
  unfold scheduler_state.SchedulerState.add_pool
  step with add_pool_loop0_spec as ⟨x, hx⟩
  subst_vars
  split
  · rename_i hc
    exfalso
    simp only [Bool.false_or, List.any_eq_true, decide_eq_true_eq] at hc
    obtain ⟨q, hq, hqk⟩ := hc
    exact hrk q (by simpa using hq) hqk
  step with shares_worker_key_spec as ⟨b, hb⟩
  have hbt : b = true := by
    rw [hb]
    obtain ⟨s, hs, hw⟩ := hdup
    simp only [List.any_eq_true]
    exact ⟨s, hs, anyHasW_iff.mpr (mem_allWorkerKeys.mp hw)⟩
  split
  · simp
  · rename_i hc
    exact absurd hbt hc

/-- 拒否（全正当性）：未登録のリポジトリへの登録は、必ず `Err RepoNotFound` を返し、状態を変えない。 -/
theorem scheduler_register_worker_rejects_unknown_repo (σ : scheduler_state.SchedulerState)
    (rk : repo_key.RepoKey) (w : worker_key.WorkerKey) (hnone : ∀ q ∈ σ.pools.val, q.repo_key ≠ rk) :
    scheduler_state.SchedulerState.register_worker σ rk w ⦃ r σ' => r = .Err .RepoNotFound ∧ σ' = σ ⦄ := by
  unfold scheduler_state.SchedulerState.register_worker
  step with find_pool_index_spec as ⟨o, ho⟩
  have : σ.pools.val.findIdx? (fun q => decide (q.repo_key = rk)) = none := by
    rw [List.findIdx?_eq_none_iff]
    intro q hq
    simpa using hnone q hq
  rw [this] at ho
  cases o with
  | none => simp
  | some _ => simp at ho

/-- 拒否（全正当性）：いずれかのプールに登録済みのワーカーは、どのリポジトリにも登録できず、必ず
`Err DuplicateWorkerKey` を返して状態を変えない（登録先のリポジトリは存在するとする）。 -/
theorem scheduler_register_worker_rejects_duplicate (σ : scheduler_state.SchedulerState)
    (rk : repo_key.RepoKey) (w : worker_key.WorkerKey) (hrk : ∃ q ∈ σ.pools.val, q.repo_key = rk)
    (hw : w ∈ allWorkerKeys σ) :
    scheduler_state.SchedulerState.register_worker σ rk w ⦃ r σ' => r = .Err .DuplicateWorkerKey ∧ σ' = σ ⦄ := by
  unfold scheduler_state.SchedulerState.register_worker
  step with find_pool_index_spec as ⟨o, ho⟩
  cases o with
  | none =>
    obtain ⟨q, hq, hqk⟩ := hrk
    simp only [Option.map_none] at ho
    have := List.findIdx?_eq_none_iff.mp ho.symm q hq
    simp [hqk] at this
  | some idx =>
    simp only
    step with has_worker_key_spec as ⟨b, hb⟩
    have hbt : b = true := by rw [hb]; exact anyHasW_iff.mpr (mem_allWorkerKeys.mp hw)
    simp [hbt]

end WorkstealDomainProofs

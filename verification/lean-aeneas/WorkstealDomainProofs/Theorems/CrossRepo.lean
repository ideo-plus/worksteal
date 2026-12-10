import WorkstealDomainProofs.Scheduler.WellFormed
import WorkstealDomainProofs.Theorems.WorkerCap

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

/-- `add_pool` は `SchedulerWellFormed` を保つ。取り込んだプールの `WellFormed` は `is_well_formed` の検査結果から
導く（`is_well_formed_sound`）ので、前提には置かない。 -/
theorem schedulerWellFormed_add_pool {σ σ' : scheduler_state.SchedulerState} {p : repo_pool.RepoPool} {r}
    (h : SchedulerWellFormed σ)
    (hx : scheduler_state.SchedulerState.add_pool σ p = ok (r, σ')) : SchedulerWellFormed σ' := by
  unfold scheduler_state.SchedulerState.add_pool at hx
  pstep hx as ⟨v, ghb, gb, fe, pool1, dup⟩ hx0
  have hx0' := spec_of_eq_ok (add_pool_loop_spec σ p 0#usize false) hx0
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
  pstep hx as b2 hb2
  split at hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  pstep hx as b3 hb3
  split at hx
  swap
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  rename_i hb3t
  subst hb3t
  have hp := is_well_formed_sound hb3
  pstep hx as v1 hv1
  simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
  obtain ⟨-, rfl⟩ := hx
  have hv := vec_push_eq_ok hv1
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

/-- `set_host_budget` はプール列と `next_epoch` を変えないので、`SchedulerWellFormed` を保つ。 -/
theorem schedulerWellFormed_set_host_budget {σ σ' : scheduler_state.SchedulerState} {hb}
    (h : SchedulerWellFormed σ) (hx : scheduler_state.SchedulerState.set_host_budget σ hb = ok σ') :
    SchedulerWellFormed σ' := by
  unfold scheduler_state.SchedulerState.set_host_budget at hx
  simp only [ok_eq_ok_iff] at hx
  subst hx
  exact ⟨h.pools_wf, h.cross, h.repo_keys_nodup⟩

/-- `remove_pool` の再構築ループ：残したプールの列は元の列の部分列である。 -/
theorem remove_pool_loop_ok (L : List repo_pool.RepoPool) (v : alloc.vec.Vec repo_pool.RepoPool) (idx : Usize)
    (kept : alloc.vec.Vec repo_pool.RepoPool) (removed : Option repo_pool.RepoPool) (i : Usize)
    (hlen : v.val.length = L.length)
    (hsame : ∀ j (hj : j < v.val.length) (hjL : j < L.length), i.val ≤ j → v.val[j] = L[j])
    (hk : kept.val.Sublist (L.take i.val)) {kept' removed'}
    (hx : scheduler_state.SchedulerState.remove_pool_loop v idx kept removed i = ok (kept', removed')) :
    kept'.val.Sublist L := by
  unfold scheduler_state.SchedulerState.remove_pool_loop at hx
  dsimp only at hx
  split at hx
  · rename_i hlt
    have hlt' : i.val < v.val.length := by scalar_tac
    have hltL : i.val < L.length := by omega
    pidx hx as hi
    pstep hx as ph hph
    pmut hx
    simp only [core.mem.replace, Aeneas.Std.uncurry_apply_pair] at hx
    have hvi : v.val[i.val] = L[i.val] := hsame i.val hlt' hltL (Nat.le_refl _)
    have htake : L.take (i.val + 1) = L.take i.val ++ [L[i.val]] := by
      rw [List.take_add_one, List.getElem?_eq_getElem hltL]; rfl
    pstep hx as ⟨v1, kept1, removed1⟩ hb
    pstep hx as i2 hi2
    have hi2' := usize_add_one_eq_ok hi2
    have hsame' : ∀ j (hj : j < (v.set i ph).val.length) (hjL : j < L.length), i2.val ≤ j →
        (v.set i ph).val[j] = L[j] := by
      intro j hj hjL hij
      have hne : i.val ≠ j := by omega
      simp only [alloc.vec.Vec.set_val_eq] at hj ⊢
      rw [List.getElem_set_ne hne]
      exact hsame j (by simpa using hj) hjL (by omega)
    have hlen' : (v.set i ph).val.length = L.length := by simp [alloc.vec.Vec.set_val_eq, hlen]
    split at hb
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hb
      obtain ⟨rfl, rfl, rfl⟩ := hb
      refine remove_pool_loop_ok L _ idx kept _ i2 hlen' hsame' ?_ hx
      rw [hi2', htake]
      exact hk.trans (List.sublist_append_left _ _)
    · pstep hb as k1 hk1
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hb
      obtain ⟨rfl, rfl, rfl⟩ := hb
      refine remove_pool_loop_ok L _ idx k1 removed i2 hlen' hsame' ?_ hx
      rw [vec_push_eq_ok hk1, hi2', htake, hvi]
      exact hk.append (List.Sublist.refl _)
  · rename_i hge
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨rfl, -⟩ := hx
    have hle : L.length ≤ i.val := by scalar_tac
    rwa [List.take_of_length_le hle] at hk
termination_by L.length - i.val
decreasing_by all_goals scalar_tac

/-- プール列を部分列へ置き換えても、`SchedulerWellFormed` は保たれる。 -/
theorem schedulerWellFormed_sublist {σ : scheduler_state.SchedulerState} (h : SchedulerWellFormed σ)
    {kept : alloc.vec.Vec repo_pool.RepoPool} (hsub : kept.val.Sublist σ.pools.val) :
    SchedulerWellFormed { σ with pools := kept } :=
  ⟨fun q hq => h.pools_wf q (hsub.subset hq), List.Pairwise.sublist hsub h.cross,
    List.Nodup.sublist (hsub.map _) h.repo_keys_nodup⟩

/-- `remove_pool` は `SchedulerWellFormed` を保つ（残すプールは元の列の部分列）。 -/
theorem schedulerWellFormed_remove_pool {σ σ' : scheduler_state.SchedulerState} {rk r}
    (h : SchedulerWellFormed σ) (hx : scheduler_state.SchedulerState.remove_pool σ rk = ok (r, σ')) :
    SchedulerWellFormed σ' := by
  unfold scheduler_state.SchedulerState.remove_pool at hx
  pstep hx as o ho
  cases o with
  | none => simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
  | some idx =>
    simp only at hx
    pidx hx as hi
    pstep hx as n hn
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; rw [← hx.2]; exact h
    · pstep hx as ⟨kept, removed⟩ hl
      have hsub := remove_pool_loop_ok σ.pools.val σ.pools idx _ none 0#usize rfl (fun _ _ _ _ => rfl)
        (by simp) hl
      split at hx <;> simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx <;> obtain ⟨-, rfl⟩ := hx <;>
        exact schedulerWellFormed_sublist h hsub

theorem schedulerWellFormed_step {σ σ' : scheduler_state.SchedulerState} (h : SchedulerWellFormed σ)
    (hs : SchedStep σ σ') : SchedulerWellFormed σ' := by
  cases hs with
  | add_pool hx => exact schedulerWellFormed_add_pool h hx
  | set_global_paused hx =>
    unfold scheduler_state.SchedulerState.set_global_paused at hx
    simp only [ok_eq_ok_iff] at hx
    subst hx
    exact ⟨h.pools_wf, h.cross, h.repo_keys_nodup⟩
  | set_host_budget hx => exact schedulerWellFormed_set_host_budget h hx
  | register_worker hx => exact schedulerWellFormed_register_worker h hx
  | remove_pool hx => exact schedulerWellFormed_remove_pool h hx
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
  step with add_pool_loop_spec as ⟨x, hx⟩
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

/-- 拒否（全正当性）：未登録のリポジトリの削除は、必ず `Err RepoNotFound` を返し、状態を変えない。 -/
theorem remove_pool_rejects_not_found (σ : scheduler_state.SchedulerState) (rk : repo_key.RepoKey)
    (hnone : ∀ q ∈ σ.pools.val, q.repo_key ≠ rk) :
    scheduler_state.SchedulerState.remove_pool σ rk ⦃ r σ' => r = .Err .RepoNotFound ∧ σ' = σ ⦄ := by
  unfold scheduler_state.SchedulerState.remove_pool
  step with find_pool_index_spec as ⟨o, ho⟩
  have : σ.pools.val.findIdx? (fun q => decide (q.repo_key = rk)) = none := by
    rw [List.findIdx?_eq_none_iff]
    intro q hq
    simpa using hnone q hq
  rw [this] at ho
  cases o with
  | none => simp
  | some _ => simp at ho

/-- 拒否（全正当性）：稼働ワーカー（`Busy` / `Draining`）が残るリポジトリの削除は、必ず `Err RepoHasBusyWorkers` を
返し、状態を変えない。 -/
theorem remove_pool_rejects_busy (σ : scheduler_state.SchedulerState) (rk : repo_key.RepoKey)
    (hex : ∃ q ∈ σ.pools.val, q.repo_key = rk) (hbusy : ∀ q ∈ σ.pools.val, q.repo_key = rk → 0 < busyN q) :
    scheduler_state.SchedulerState.remove_pool σ rk ⦃ r σ' => r = .Err .RepoHasBusyWorkers ∧ σ' = σ ⦄ := by
  unfold scheduler_state.SchedulerState.remove_pool
  step with find_pool_index_spec as ⟨o, ho⟩
  cases o with
  | none =>
    obtain ⟨q, hq, hqk⟩ := hex
    simp only [Option.map_none] at ho
    have := List.findIdx?_eq_none_iff.mp ho.symm q hq
    simp [hqk] at this
  | some idx =>
    simp only [Option.map_some] at ho
    obtain ⟨hidx, hk, -⟩ := List.findIdx?_eq_some_iff_getElem.mp ho.symm
    simp only
    step as ⟨q, hq⟩
    step with busy_count_spec as ⟨n, hn⟩
    have hpos : 0 < n.val := by
      rw [hn, hq]
      exact hbusy _ (List.getElem_mem hidx) (by simpa using hk)
    have hgt : n > 0#usize := by scalar_tac
    simp [hgt]

/-- 拒否（全正当性、G4）：`RepoKey`・`WorkerKey`・有効リースの epoch の検査を通るが `is_well_formed` が `false` を返す
プールは、必ず `Err PoolNotWellFormed` で拒否され、状態を変えない。 -/
theorem add_pool_rejects_ill_formed (σ : scheduler_state.SchedulerState) (p : repo_pool.RepoPool)
    (hrk : ∀ q ∈ σ.pools.val, q.repo_key ≠ p.repo_key)
    (hw : ∀ s ∈ p.slots.val, s.worker_key ∉ allWorkerKeys σ)
    (hep : ∀ t ∈ p.tasks.val, ∀ l, t.active_lease = some l → l.epoch.val < σ.next_epoch.val)
    (hill : well_formedness.is_well_formed p σ.next_epoch = ok false) :
    scheduler_state.SchedulerState.add_pool σ p ⦃ r σ' => r = .Err .PoolNotWellFormed ∧ σ' = σ ⦄ := by
  unfold scheduler_state.SchedulerState.add_pool
  step with add_pool_loop_spec as ⟨x, hx⟩
  subst_vars
  split
  · rename_i hc
    exfalso
    simp only [Bool.false_or, List.any_eq_true, decide_eq_true_eq] at hc
    obtain ⟨q, hq, hqk⟩ := hc
    exact hrk q (by simpa using hq) hqk
  step with shares_worker_key_spec as ⟨b, hb⟩
  have hbf : b = false := by
    rw [hb]
    simp only [List.any_eq_false]
    intro s hs hcontra
    exact hw s hs (mem_allWorkerKeys.mpr (anyHasW_iff.mp hcontra))
  subst hbf
  simp only [Bool.false_eq_true, ↓reduceIte]
  step with has_lease_not_below_loop_false _ _ 0#usize hep as ⟨b2, hb2⟩
  subst hb2
  simp only [Bool.false_eq_true, ↓reduceIte]
  simp [hill]

end WorkstealDomainProofs

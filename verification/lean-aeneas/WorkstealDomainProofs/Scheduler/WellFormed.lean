import WorkstealDomainProofs.Preservation.Reach

/-! `SchedulerState` 層：プールをまたぐ `WorkerKey` の一意性と、その到達可能性。

`SchedulerState` には、プールへ処理を振り分ける抽出関数がない。Shell は `pools[i]` と共有の `next_epoch` を借用して
プール単位の遷移を呼ぶ。`SchedStep.pool` はこの操作を手で書いた持ち上げとして表す。

前提（Shell の規約）：
- `SchedulerState` が管理するプールへのワーカー登録は `SchedulerState::register_worker` を通す。
  `SchedStep.pool` の前提 `NoNewWorkers` は、プール単位の遷移が新しい `WorkerKey` を持ち込まないことを表す。
  公開 27 遷移のうち新しいスロットを足すのは `RepoPool::register_worker` だけである。
- `add_pool` で取り込むプールは `WellFormed` である（`add_pool` はリースの epoch しか検査しない。取り込むプールの
  整合性は Shell の復元処理の責務）。
- Shell は公開遷移以外で `SchedulerState` と `RepoPool` のフィールドを書き換えない。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- プールのワーカーキーの列。 -/
def wks (p : repo_pool.RepoPool) : List worker_key.WorkerKey := p.slots.val.map (·.worker_key)

/-- 全プールのワーカーキー。 -/
def allWorkerKeys (σ : scheduler_state.SchedulerState) : List worker_key.WorkerKey := σ.pools.val.flatMap wks

/-- `SchedulerState` の整合条件：各プールが共有の `next_epoch` の下で `WellFormed` で、異なるプールのワーカーキーは
交わらない。 -/
structure SchedulerWellFormed (σ : scheduler_state.SchedulerState) : Prop where
  pools_wf : ∀ p ∈ σ.pools.val, WellFormed p σ.next_epoch
  cross : σ.pools.val.Pairwise fun a b => (wks a).Disjoint (wks b)

/-- プール単位の遷移が新しい `WorkerKey` を持ち込まない。 -/
def NoNewWorkers (p p' : repo_pool.RepoPool) : Prop := ∀ w ∈ wks p', w ∈ wks p

theorem mem_allWorkerKeys {σ : scheduler_state.SchedulerState} {w : worker_key.WorkerKey} :
    w ∈ allWorkerKeys σ ↔ ∃ q ∈ σ.pools.val, w ∈ wks q := by
  simp [allWorkerKeys, List.mem_flatMap]

/-- `SchedulerState` の遷移（公開 3 関数と、プール単位の遷移の持ち上げ）。 -/
inductive SchedStep : scheduler_state.SchedulerState → scheduler_state.SchedulerState → Prop
  | add_pool {σ σ' p r} : scheduler_state.SchedulerState.add_pool σ p = ok (r, σ') →
      WellFormed p σ.next_epoch → SchedStep σ σ'
  | set_global_paused {σ σ' b} : scheduler_state.SchedulerState.set_global_paused σ b = ok σ' → SchedStep σ σ'
  | register_worker {σ σ' rk w r} : scheduler_state.SchedulerState.register_worker σ rk w = ok (r, σ') →
      SchedStep σ σ'
  | pool {σ : scheduler_state.SchedulerState} {i : Usize} (hi : i.val < σ.pools.val.length)
      {p' : repo_pool.RepoPool} {e' : fencing_epoch.FencingEpoch} :
      Step σ.pools.val[i.val] σ.next_epoch p' e' → NoNewWorkers σ.pools.val[i.val] p' →
      SchedStep σ { σ with pools := σ.pools.set i p', next_epoch := e' }

/-- `SchedulerState::new` から `SchedStep` だけで到達できる状態。 -/
inductive SchedReachable : scheduler_state.SchedulerState → Prop
  | init {hb e σ} : scheduler_state.SchedulerState.new hb e = ok σ → SchedReachable σ
  | step {σ σ'} : SchedReachable σ → SchedStep σ σ' → SchedReachable σ'

/-! ### 検索ループの仕様（全正当性） -/

@[step]
theorem workerKey_eq_step (a b : worker_key.WorkerKey) :
    worker_key.WorkerKey.Insts.CoreCmpPartialEqWorkerKey.eq a b ⦃ r => r = decide (a = b) ⦄ := by
  rw [workerKey_eq_eq]
  simp

@[step]
theorem repoKey_eq_step (a b : repo_key.RepoKey) :
    repo_key.RepoKey.Insts.CoreCmpPartialEqRepoKey.eq a b ⦃ r => r = decide (a = b) ⦄ := by
  unfold repo_key.RepoKey.Insts.CoreCmpPartialEqRepoKey.eq
  simp

def hasW (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) : Bool := p.slots.val.any fun s => decide (s.worker_key = w)

def anyHasW (l : List repo_pool.RepoPool) (w : worker_key.WorkerKey) : Bool := l.any fun q => hasW q w

theorem hasW_iff {p : repo_pool.RepoPool} {w : worker_key.WorkerKey} : hasW p w = true ↔ w ∈ wks p := by
  simp [hasW, wks, List.any_eq_true]

theorem anyHasW_iff {l : List repo_pool.RepoPool} {w : worker_key.WorkerKey} :
    anyHasW l w = true ↔ ∃ q ∈ l, w ∈ wks q := by
  simp only [anyHasW, List.any_eq_true, hasW_iff]

theorem pool_has_worker_key_loop_spec (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) (j : Usize) :
    scheduler_state.pool_has_worker_key_loop p w j ⦃ b =>
      b = (p.slots.val.drop j.val).any fun s => decide (s.worker_key = w) ⦄ := by
  unfold scheduler_state.pool_has_worker_key_loop
  by_cases hlt : j.val < p.slots.val.length
  · have hc : j < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨s, hs⟩
    have hdrop : p.slots.val.drop j.val = s :: p.slots.val.drop (j.val + 1) := by
      rw [hs]; exact List.drop_eq_getElem_cons hlt
    step as ⟨b0, hb0⟩
    by_cases hk : s.worker_key = w
    · simp [hb0, hk, hdrop]
    · simp only [hb0, hk, decide_false, Bool.false_eq_true, ↓reduceIte]
      step as ⟨j2, hj2⟩
      step with pool_has_worker_key_loop_spec p w j2 as ⟨b, hb⟩
      rw [hb, hdrop, hj2]
      simp [hk]
  · have hc : ¬ j < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : p.slots.val.drop j.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this]
termination_by p.slots.val.length - j.val
decreasing_by scalar_decr_tac

@[step]
theorem pool_has_worker_key_spec (p : repo_pool.RepoPool) (w : worker_key.WorkerKey) :
    scheduler_state.pool_has_worker_key p w ⦃ b => b = hasW p w ⦄ := by
  unfold scheduler_state.pool_has_worker_key
  step with pool_has_worker_key_loop_spec as ⟨b, hb⟩
  simpa [hasW] using hb

theorem has_worker_key_loop_spec (σ : scheduler_state.SchedulerState) (w : worker_key.WorkerKey) (i : Usize) :
    scheduler_state.SchedulerState.has_worker_key_loop σ w i ⦃ b => b = anyHasW (σ.pools.val.drop i.val) w ⦄ := by
  unfold scheduler_state.SchedulerState.has_worker_key_loop
  by_cases hlt : i.val < σ.pools.val.length
  · have hc : i < alloc.vec.Vec.len σ.pools := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨q, hq⟩
    have hdrop : σ.pools.val.drop i.val = q :: σ.pools.val.drop (i.val + 1) := by
      rw [hq]; exact List.drop_eq_getElem_cons hlt
    step as ⟨b, hb⟩
    subst hb
    split
    · rename_i hk
      simp [hk, hdrop, anyHasW]
    · rename_i hk
      step as ⟨i2, hi2⟩
      step with has_worker_key_loop_spec σ w i2 as ⟨b2, hb2⟩
      rw [hb2, hdrop, hi2]
      simp [anyHasW, hk]
  · have hc : ¬ i < alloc.vec.Vec.len σ.pools := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : σ.pools.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this, anyHasW]
termination_by σ.pools.val.length - i.val
decreasing_by scalar_decr_tac

@[step]
theorem has_worker_key_spec (σ : scheduler_state.SchedulerState) (w : worker_key.WorkerKey) :
    scheduler_state.SchedulerState.has_worker_key σ w ⦃ b => b = anyHasW σ.pools.val w ⦄ := by
  unfold scheduler_state.SchedulerState.has_worker_key
  step with has_worker_key_loop_spec as ⟨b, hb⟩
  simpa using hb

theorem shares_worker_key_loop_spec (σ : scheduler_state.SchedulerState) (p : repo_pool.RepoPool) (s : Usize) :
    scheduler_state.SchedulerState.shares_worker_key_loop σ p s ⦃ b =>
      b = (p.slots.val.drop s.val).any fun x => anyHasW σ.pools.val x.worker_key ⦄ := by
  unfold scheduler_state.SchedulerState.shares_worker_key_loop
  by_cases hlt : s.val < p.slots.val.length
  · have hc : s < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨x, hxs⟩
    have hdrop : p.slots.val.drop s.val = x :: p.slots.val.drop (s.val + 1) := by
      rw [hxs]; exact List.drop_eq_getElem_cons hlt
    step as ⟨b, hb⟩
    subst hb
    split
    · rename_i hk
      simp [hk, hdrop]
    · rename_i hk
      step as ⟨s2, hs2⟩
      step with shares_worker_key_loop_spec σ p s2 as ⟨b2, hb2⟩
      rw [hb2, hdrop, hs2]
      simp [hk]
  · have hc : ¬ s < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : p.slots.val.drop s.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this]
termination_by p.slots.val.length - s.val
decreasing_by scalar_decr_tac

@[step]
theorem shares_worker_key_spec (σ : scheduler_state.SchedulerState) (p : repo_pool.RepoPool) :
    scheduler_state.SchedulerState.shares_worker_key σ p ⦃ b =>
      b = p.slots.val.any fun x => anyHasW σ.pools.val x.worker_key ⦄ := by
  unfold scheduler_state.SchedulerState.shares_worker_key
  step with shares_worker_key_loop_spec as ⟨b, hb⟩
  simpa using hb

theorem add_pool_loop0_spec (σ : scheduler_state.SchedulerState) (p : repo_pool.RepoPool) (i : Usize) (dup : Bool) :
    scheduler_state.SchedulerState.add_pool_loop0 σ p i dup ⦃ x =>
      x = (σ.pools, σ.host_budget, σ.global_paused, σ.next_epoch, p,
        dup || (σ.pools.val.drop i.val).any fun q => decide (q.repo_key = p.repo_key)) ⦄ := by
  unfold scheduler_state.SchedulerState.add_pool_loop0
  by_cases hlt : i.val < σ.pools.val.length
  · have hc : i < alloc.vec.Vec.len σ.pools := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨q, hq⟩
    have hdrop : σ.pools.val.drop i.val = q :: σ.pools.val.drop (i.val + 1) := by
      rw [hq]; exact List.drop_eq_getElem_cons hlt
    step as ⟨b0, hb0⟩
    subst hb0
    split
    · rename_i hk
      step as ⟨i2, hi2⟩
      step with add_pool_loop0_spec σ p i2 _ as ⟨x, hx⟩
      rw [hx, hdrop, hi2]
      simp at hk
      simp [hk]
    · rename_i hk
      step as ⟨i2, hi2⟩
      step with add_pool_loop0_spec σ p i2 _ as ⟨x, hx⟩
      rw [hx, hdrop, hi2]
      simp at hk
      simp [hk]
  · have hc : ¬ i < alloc.vec.Vec.len σ.pools := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : σ.pools.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this]
termination_by σ.pools.val.length - i.val
decreasing_by all_goals scalar_tac

/-- epoch 検査ループ：成功なら末尾に追加し、失敗ならプール列を変えない。 -/
theorem add_pool_loop1_ok (v : alloc.vec.Vec repo_pool.RepoPool) (fe : fencing_epoch.FencingEpoch)
    (p : repo_pool.RepoPool) (t : Usize) {r v'}
    (hx : scheduler_state.SchedulerState.add_pool_loop1 v fe p t = ok (r, v')) :
    v' = v ∨ v'.val = v.val ++ [p] := by
  unfold scheduler_state.SchedulerState.add_pool_loop1 at hx
  dsimp only at hx
  split at hx
  · pidx hx as hti
    split at hx
    · pstep hx as t2 ht2
      have := uadd_eq_ok ht2
      exact add_pool_loop1_ok v fe p t2 hx
    · pstep hx as a ha
      pstep hx as b hb
      split at hx
      · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
        exact Or.inl hx.2.symm
      · pstep hx as t2 ht2
        have := uadd_eq_ok ht2
        exact add_pool_loop1_ok v fe p t2 hx
  · pstep hx as v1 hv1
    simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    exact Or.inr (vec_push_eq_ok hv1)
termination_by p.tasks.val.length - t.val
decreasing_by all_goals scalar_tac

theorem find_pool_index_loop_spec (σ : scheduler_state.SchedulerState) (rk : repo_key.RepoKey) (i : Usize) :
    scheduler_state.SchedulerState.find_pool_index_loop σ rk i ⦃ o =>
      o.map (·.val) = ((σ.pools.val.drop i.val).findIdx? fun q => decide (q.repo_key = rk)).map (i.val + ·) ⦄ := by
  unfold scheduler_state.SchedulerState.find_pool_index_loop
  by_cases hlt : i.val < σ.pools.val.length
  · have hc : i < alloc.vec.Vec.len σ.pools := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨q, hq⟩
    have hdrop : σ.pools.val.drop i.val = q :: σ.pools.val.drop (i.val + 1) := by
      rw [hq]; exact List.drop_eq_getElem_cons hlt
    step as ⟨b0, hb0⟩
    by_cases hk : q.repo_key = rk
    · simp [hb0, hk, hdrop, List.findIdx?_cons]
    · simp only [hb0, hk, decide_false, Bool.false_eq_true, ↓reduceIte]
      step as ⟨i2, hi2⟩
      step with find_pool_index_loop_spec σ rk i2 as ⟨o, ho⟩
      rw [ho, hdrop, hi2]
      simp only [List.findIdx?_cons, hk, decide_false, Bool.false_eq_true, ↓reduceIte]
      cases List.findIdx? (fun q => decide (q.repo_key = rk)) (List.drop (i.val + 1) σ.pools.val) <;> simp
      omega
  · have hc : ¬ i < alloc.vec.Vec.len σ.pools := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : σ.pools.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this]
termination_by σ.pools.val.length - i.val
decreasing_by scalar_decr_tac

@[step]
theorem find_pool_index_spec (σ : scheduler_state.SchedulerState) (rk : repo_key.RepoKey) :
    scheduler_state.SchedulerState.find_pool_index σ rk ⦃ o =>
      o.map (·.val) = σ.pools.val.findIdx? fun q => decide (q.repo_key = rk) ⦄ := by
  unfold scheduler_state.SchedulerState.find_pool_index
  step with find_pool_index_loop_spec as ⟨o, ho⟩
  simpa using ho

end WorkstealDomainProofs

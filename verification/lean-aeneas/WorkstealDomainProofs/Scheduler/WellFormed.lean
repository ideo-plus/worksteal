import WorkstealDomainProofs.Preservation.Keys
import WorkstealDomainProofs.Spec.WellFormedCheck

/-! `SchedulerState` 層：プールをまたぐ `WorkerKey` の一意性と、その到達可能性。

`SchedulerState` には、プールへ処理を振り分ける抽出関数がない。Shell は `pools[i]` と共有の `next_epoch` を借用して
プール単位の遷移を呼ぶ。`SchedStep.pool` はこの操作を手で書いた持ち上げとして表す。

前提（Shell の規約）：
- `SchedulerState` が管理するプールへのワーカー登録は `SchedulerState::register_worker` を通す。`SchedStep.pool` は、
  公開 29 遷移から `RepoPool::register_worker` を除いた 28 遷移（`PoolStep`、関数の同一性で分ける）の持ち上げである。
  28 遷移が新しい `WorkerKey` を持ち込まずリポジトリキーを変えないことは `poolStep_keys`（`Preservation/Keys.lean`）で
  機械証明している。
- Shell は公開遷移以外で `SchedulerState` と `RepoPool` のフィールドを書き換えない。

`add_pool` は取り込むプールを `is_well_formed` で検査するので、取り込んだプールの `WellFormed` は
`is_well_formed_sound` から導く（`SchedStep.add_pool` は前提を持たない）。永続化からの復元（hydrate）は
「永続化済みの `next_epoch` で `SchedulerState::new` → プールごとに `add_pool`」とし、復元した状態は `SchedReachable` に入る。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 全プールのワーカーキー。 -/
def allWorkerKeys (σ : scheduler_state.SchedulerState) : List worker_key.WorkerKey := σ.pools.val.flatMap wks

/-- `SchedulerState` の整合条件：各プールが共有の `next_epoch` の下で `WellFormed` で、異なるプールのワーカーキーは
交わらず、`RepoKey` は重複しない。 -/
structure SchedulerWellFormed (σ : scheduler_state.SchedulerState) : Prop where
  pools_wf : ∀ p ∈ σ.pools.val, WellFormed p σ.next_epoch
  cross : σ.pools.val.Pairwise fun a b => (wks a).Disjoint (wks b)
  repo_keys_nodup : (σ.pools.val.map (·.repo_key)).Nodup

theorem mem_allWorkerKeys {σ : scheduler_state.SchedulerState} {w : worker_key.WorkerKey} :
    w ∈ allWorkerKeys σ ↔ ∃ q ∈ σ.pools.val, w ∈ wks q := by
  simp [allWorkerKeys, List.mem_flatMap]

/-- `SchedulerState` の遷移（公開 5 関数と、プール単位の遷移の持ち上げ）。 -/
inductive SchedStep : scheduler_state.SchedulerState → scheduler_state.SchedulerState → Prop
  | add_pool {σ σ' p r} : scheduler_state.SchedulerState.add_pool σ p = ok (r, σ') → SchedStep σ σ'
  | set_global_paused {σ σ' b} : scheduler_state.SchedulerState.set_global_paused σ b = ok σ' → SchedStep σ σ'
  | set_host_budget {σ σ' hb} : scheduler_state.SchedulerState.set_host_budget σ hb = ok σ' → SchedStep σ σ'
  | register_worker {σ σ' rk w r} : scheduler_state.SchedulerState.register_worker σ rk w = ok (r, σ') →
      SchedStep σ σ'
  | remove_pool {σ σ' rk r} : scheduler_state.SchedulerState.remove_pool σ rk = ok (r, σ') → SchedStep σ σ'
  | pool {σ : scheduler_state.SchedulerState} {i : Usize} (hi : i.val < σ.pools.val.length)
      {p' : repo_pool.RepoPool} {e' : fencing_epoch.FencingEpoch} :
      PoolStep σ.pools.val[i.val] σ.next_epoch p' e' →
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
  simp [hasW, wks, wkl, List.any_eq_true]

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

theorem add_pool_loop_spec (σ : scheduler_state.SchedulerState) (p : repo_pool.RepoPool) (i : Usize) (dup : Bool) :
    scheduler_state.SchedulerState.add_pool_loop σ p i dup ⦃ x =>
      x = (σ.pools, σ.host_budget, σ.global_paused, σ.next_epoch, p,
        dup || (σ.pools.val.drop i.val).any fun q => decide (q.repo_key = p.repo_key)) ⦄ := by
  unfold scheduler_state.SchedulerState.add_pool_loop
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
      step with add_pool_loop_spec σ p i2 _ as ⟨x, hx⟩
      rw [hx, hdrop, hi2]
      simp at hk
      simp [hk]
    · rename_i hk
      step as ⟨i2, hi2⟩
      step with add_pool_loop_spec σ p i2 _ as ⟨x, hx⟩
      rw [hx, hdrop, hi2]
      simp at hk
      simp [hk]
  · have hc : ¬ i < alloc.vec.Vec.len σ.pools := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : σ.pools.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this]
termination_by σ.pools.val.length - i.val
decreasing_by all_goals scalar_tac

/-- 有効リースの epoch 検査：すべての有効リースが `e` より古ければ、必ず `false` を返す。 -/
theorem has_lease_not_below_loop_false (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) (t : Usize)
    (hall : ∀ x ∈ p.tasks.val, ∀ l, x.active_lease = some l → l.epoch.val < e.val) :
    scheduler_state.has_lease_not_below_loop p e t ⦃ b => b = false ⦄ := by
  unfold scheduler_state.has_lease_not_below_loop
  by_cases hlt : t.val < p.tasks.val.length
  · have hc : t < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨x, hx⟩
    split
    · step as ⟨t2, ht2⟩
      exact has_lease_not_below_loop_false p e t2 hall
    · rename_i l hl
      have hlt2 := hall x (by rw [hx]; exact List.getElem_mem hlt) l hl
      simp only [fencing_epoch.FencingEpoch.get, bind_ok]
      split
      · rename_i hge
        exfalso
        scalar_tac
      · step as ⟨t2, ht2⟩
        exact has_lease_not_below_loop_false p e t2 hall
  · have hc : ¬ t < alloc.vec.Vec.len p.tasks := by scalar_tac
    simp [hc]
termination_by p.tasks.val.length - t.val
decreasing_by all_goals scalar_decr_tac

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

import WorkstealDomainProofs.Invariant.WellFormed

/-! 定理 2 `repo_worker_cap_preserved`：稼働中（`Busy` / `Draining`）のワーカー数は常に `max_workers` 以下で、
稼働数を下回る `max_workers` への縮小は拒否される（`REQ-WS-005`、`REQ-WS-006`）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 稼働中スロット数。 -/
def busyN (p : repo_pool.RepoPool) : Nat := p.slots.val.countP fun s => isLeased s.state

theorem busy_count_loop_spec (p : repo_pool.RepoPool) (count i : Std.Usize) (hci : count.val ≤ i.val) :
    repo_pool.RepoPool.busy_count_loop p count i ⦃ n =>
      n.val = count.val + (p.slots.val.drop i.val).countP fun s => isLeased s.state ⦄ := by
  unfold repo_pool.RepoPool.busy_count_loop
  by_cases hlt : i.val < p.slots.val.length
  · have hc : i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨ws, hws⟩
    have hdrop : p.slots.val.drop i.val = ws :: p.slots.val.drop (i.val + 1) := by
      rw [hws]
      exact List.drop_eq_getElem_cons hlt
    rw [hdrop]
    split
    · rename_i hst
      simp only [bind_ok, Bool.false_eq_true, ↓reduceIte]
      step as ⟨i2, hi2⟩
      step as ⟨n, hn⟩
      have hl : isLeased ws.state = false := by rw [hst]; rfl
      rw [hn, hi2, List.countP_cons, hl]
      simp
    · rename_i hst
      simp only [bind_ok, ↓reduceIte]
      step as ⟨count1, hcount1⟩
      step as ⟨i2, hi2⟩
      step as ⟨n, hn⟩
      have hl : isLeased ws.state = true := by rw [hst]; rfl
      rw [hn, hi2, hcount1, List.countP_cons, hl]
      simp only [↓reduceIte]
      omega
    · rename_i hst
      simp only [bind_ok, ↓reduceIte]
      step as ⟨count1, hcount1⟩
      step as ⟨i2, hi2⟩
      step as ⟨n, hn⟩
      have hl : isLeased ws.state = true := by rw [hst]; rfl
      rw [hn, hi2, hcount1, List.countP_cons, hl]
      simp only [↓reduceIte]
      omega
    · rename_i hst
      simp only [bind_ok, Bool.false_eq_true, ↓reduceIte]
      step as ⟨i2, hi2⟩
      step as ⟨n, hn⟩
      have hl : isLeased ws.state = false := by rw [hst]; rfl
      rw [hn, hi2, List.countP_cons, hl]
      simp
  · have hc : ¬ i < alloc.vec.Vec.len p.slots := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : p.slots.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this]
termination_by p.slots.val.length - i.val
decreasing_by all_goals scalar_decr_tac

@[step]
theorem busy_count_spec (p : repo_pool.RepoPool) :
    repo_pool.RepoPool.busy_count p ⦃ n => n.val = busyN p ⦄ := by
  unfold repo_pool.RepoPool.busy_count
  step with busy_count_loop_spec as ⟨n, hn⟩
  simpa [busyN] using hn

/-- 枠上限厳守：`WellFormed` な状態では稼働中ワーカー数は `max_workers` 以下である。

この定理は `WellFormed` を仮定した状態の性質である。公開 27 遷移での保存は `wellFormed_step`、任意の到達可能状態での
上限は `repo_worker_cap_reachable`（`Theorems/Reachable.lean`）で示した。 -/
theorem repo_worker_cap_preserved {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) :
    repo_pool.RepoPool.busy_count p ⦃ n => n.val ≤ p.max_workers.val ⦄ := by
  step as ⟨n, hn⟩
  rw [hn, busyN]
  exact (List.countP_le_length).trans h.slots_le_cap

/-- 稼働数を下回る `max_workers` への再読込は `MaxWorkersShrinkBelowBusy` で拒否され、プールは変わらない。 -/
theorem reload_rejects_shrink_below_busy (p : repo_pool.RepoPool) (m : max_workers.MaxWorkers)
    (hm : m.val < busyN p) :
    decision.apply_max_workers_reload p m ⦃ r p' => r = .Err .MaxWorkersShrinkBelowBusy ∧ p' = p ⦄ := by
  unfold decision.apply_max_workers_reload decision.validate_max_workers_reload max_workers.MaxWorkers.as_usize
  step as ⟨x, hx⟩
  have hlt : UScalar.cast UScalarTy.Usize m < x := by
    rw [UScalar.lt_equiv, U16.cast_Usize_val_eq, hx]
    exact hm
  simp only [hlt, ↓reduceIte]
  step*

end WorkstealDomainProofs

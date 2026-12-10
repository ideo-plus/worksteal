import WorkstealDomainProofs.Basic

/-! `pool_queries` の検索関数の仕様。いずれも常に成功し、List 上の参照仕様と一致する。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

theorem taskKey_eq_spec (a b : task_key.TaskKey) :
    task_key.TaskKey.Insts.CoreCmpPartialEqTaskKey.eq a b = ok (decide (a = b)) := by
  unfold task_key.TaskKey.Insts.CoreCmpPartialEqTaskKey.eq
  obtain ⟨ah, al⟩ := a
  obtain ⟨bh, bl⟩ := b
  by_cases hh : ah = bh <;> by_cases hl : al = bl <;> simp [hh, hl]

@[step]
theorem taskKey_eq_step (a b : task_key.TaskKey) :
    task_key.TaskKey.Insts.CoreCmpPartialEqTaskKey.eq a b ⦃ r => r = decide (a = b) ⦄ := by
  rw [taskKey_eq_spec]
  simp

/-- タスク列の中で、キーが `k` に一致する最初の位置。 -/
def findKey (l : List task.Task) (k : task_key.TaskKey) : Option Nat :=
  l.findIdx? fun t => decide (t.key = k)

theorem find_task_index_loop_spec (pool : repo_pool.RepoPool) (k : task_key.TaskKey) (i : Std.Usize) :
    pool_queries.find_task_index_loop pool k i ⦃ o =>
      o.map (·.val) = (findKey (pool.tasks.val.drop i.val) k).map (i.val + ·) ⦄ := by
  unfold pool_queries.find_task_index_loop
  by_cases hlt : i.val < pool.tasks.val.length
  · have hc : i < alloc.vec.Vec.len pool.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    step as ⟨t, ht⟩
    have hdrop : pool.tasks.val.drop i.val = t :: pool.tasks.val.drop (i.val + 1) := by
      rw [ht]
      exact List.drop_eq_getElem_cons hlt
    step as ⟨b, hb⟩
    by_cases hk : t.key = k
    · simp [hb, hk, hdrop, findKey, List.findIdx?_cons]
    · simp only [hb, hk, decide_false, Bool.false_eq_true, ↓reduceIte]
      step as ⟨i2, hi2⟩
      step as ⟨o, ho⟩
      rw [ho, hdrop, hi2]
      simp only [findKey, List.findIdx?_cons, hk, decide_false, Bool.false_eq_true, ↓reduceIte]
      cases List.findIdx? (fun t => decide (t.key = k)) (List.drop (i.val + 1) pool.tasks.val) <;>
        simp
      omega
  · have hc : ¬ i < alloc.vec.Vec.len pool.tasks := by scalar_tac
    simp only [hc, ↓reduceIte]
    have : pool.tasks.val.drop i.val = [] := List.drop_eq_nil_of_le (Nat.le_of_not_lt hlt)
    simp [this, findKey]
termination_by pool.tasks.val.length - i.val
decreasing_by scalar_decr_tac

@[step]
theorem find_task_index_spec (pool : repo_pool.RepoPool) (k : task_key.TaskKey) :
    pool_queries.find_task_index pool k ⦃ o => o.map (·.val) = findKey pool.tasks.val k ⦄ := by
  unfold pool_queries.find_task_index
  step with find_task_index_loop_spec as ⟨o, ho⟩
  simpa using ho

end WorkstealDomainProofs

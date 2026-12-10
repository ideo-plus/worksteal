import WorkstealDomainProofs.Spec.Queries

/-! 定理 3 `stale_epoch_rejected`：旧 `epoch` または `active_lease == None` の報告は必ず `StaleEpoch` で拒否し、
状態を変更しない（`REQ-WS-018`、`REQ-WS-019`）。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- キー `k` を持つどのタスクも、epoch `e` の有効リースを持たない（タスク不在・リースなし・epoch 不一致）。 -/
def StaleFor (pool : repo_pool.RepoPool) (k : task_key.TaskKey) (e : fencing_epoch.FencingEpoch) : Prop :=
  ∀ t ∈ pool.tasks.val, t.key = k → ∀ l, t.active_lease = some l → l.epoch ≠ e

theorem findKey_some {l : List task.Task} {k : task_key.TaskKey} {j : Nat} (h : findKey l k = some j) :
    ∃ hj : j < l.length, l[j].key = k := by
  unfold findKey at h
  rw [List.findIdx?_eq_some_iff_getElem] at h
  obtain ⟨hj, hk, _⟩ := h
  exact ⟨hj, by simpa using hk⟩

theorem epoch_ne_spec (a b : fencing_epoch.FencingEpoch) :
    core.cmp.PartialEq.ne.trait_default fencing_epoch.FencingEpoch.Insts.CoreCmpPartialEqFencingEpoch a b =
      ok (decide (a ≠ b)) := by
  simp [core.cmp.PartialEq.ne.trait_default, core.cmp.PartialEq.ne.default,
    fencing_epoch.FencingEpoch.Insts.CoreCmpPartialEqFencingEpoch.eq, UScalar.eq_equiv]

/-- `verify_fencing` は古い報告を必ず `StaleEpoch` で拒否する。 -/
theorem stale_epoch_rejected (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (e : fencing_epoch.FencingEpoch) (hstale : StaleFor pool k e) :
    fencing.verify_fencing pool k e ⦃ r => r = .Err .StaleEpoch ⦄ := by
  unfold fencing.verify_fencing
  step as ⟨o, ho⟩
  cases o with
  | none => simp
  | some j =>
    obtain ⟨hj, hkey⟩ := findKey_some ho.symm
    step as ⟨t, ht⟩
    cases hl : t.active_lease with
    | none => simp
    | some l =>
      have hne : l.epoch ≠ e :=
        hstale t (by rw [ht]; exact List.getElem_mem hj) (by rw [ht]; exact hkey) l hl
      simp [epoch_ne_spec, hne]

/-- 完了報告 `verify_fencing_and_complete` は古い報告を `StaleEpoch` で拒否し、プールを変更しない。 -/
theorem stale_epoch_rejected_complete (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (e : fencing_epoch.FencingEpoch) (closed : Slice issue_number.IssueNumber)
    (now : timestamp_secs.TimestampSecs) (hstale : StaleFor pool k e) :
    fencing.verify_fencing_and_complete pool k e closed now ⦃ r p' =>
      r = .Err .StaleEpoch ∧ p' = pool ⦄ := by
  unfold fencing.verify_fencing_and_complete
  step with stale_epoch_rejected pool k e hstale as ⟨r, hr⟩
  subst hr
  step*

/-- 状態更新 `verify_fencing_and_update_status` は古い報告を `StaleEpoch` で拒否し、プールを変更しない。 -/
theorem stale_epoch_rejected_update (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (e : fencing_epoch.FencingEpoch) (now : timestamp_secs.TimestampSecs) (hstale : StaleFor pool k e) :
    fencing.verify_fencing_and_update_status pool k e now ⦃ r p' =>
      r = .Err .StaleEpoch ∧ p' = pool ⦄ := by
  unfold fencing.verify_fencing_and_update_status
  step with stale_epoch_rejected pool k e hstale as ⟨r, hr⟩
  subst hr
  step*

end WorkstealDomainProofs

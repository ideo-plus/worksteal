import WorkstealDomainProofs.Theorems.IssueDisjointness

/-! 定理 7 `pr_uniqueness_preserved`：異なるアクティブなタスクは同じ PR を持たない（`REQ-WS-034`）。

- 保存側：公開 29 遷移の `ok` で返ったステップについて示す（部分正当性。到達可能状態での主張は
  `pr_uniqueness_reachable`）。
  受理側（`link_pr_to_task` が成功した後も `WellFormed`）も同じ形である。
- 拒否側（全正当性）：
  - `link_pr_to_task`：別のアクティブなタスクが持つ PR への紐付けは、必ず `Err PrAlreadyLinked` を返す。
  - GitHub 観測：PR 検査より先に Issue 検査が走るため、結論は「`Err IssueAlreadyOwned` または `Err PrAlreadyLinked`」の
    選言になる（既存タスクでは、古い観測・Completed・適用不能のときの無視 `IgnoredOutcome` も含む）。
  - 鋭い形（`*_exact`）：Issue 衝突がないと仮定すれば、必ず `Err PrAlreadyLinked`（既存タスクでは無視も含む）を返す。
  - いずれもプールを変更しない。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- `link_pr_to_task` は、対象タスク以外のアクティブなタスクが既に持つ PR の紐付けを拒否する。 -/
theorem pr_uniqueness_rejects_link (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (pr : pr_number.PrNumber) (j : Nat) (hj : findKey pool.tasks.val k = some j)
    (hconf : ∃ i t, pool.tasks.val[i]? = some t ∧ i ≠ j ∧ isActive t.state = true ∧ t.pr_number = some pr) :
    task_ops.link_pr_to_task pool k pr ⦃ r p' => r = .Err .PrAlreadyLinked ∧ p' = pool ⦄ := by
  obtain ⟨i, t, ht, hij, hact, hpr⟩ := hconf
  unfold task_ops.link_pr_to_task
  step as ⟨o, ho⟩
  cases o with
  | none => simp [hj] at ho
  | some idx =>
    have hidx : idx.val = j := by simpa [hj] using ho
    step as ⟨b, hb⟩
    have hb' : b = true := by
      rw [hb]
      exact prConflictFrom_of_mem pr _ _ 0 i t ht (by simp [hidx]; omega) hact hpr
    simp [hb']

/-- 定理 7（保存）：公開 29 遷移は PR 一意性を保つ。 -/
theorem pr_uniqueness_preserved {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (hs : Step p e p' e') : PrUnique p' :=
  (wellFormed_step h hs).pr_unique

/-- 定理 7（受理側）：`link_pr_to_task` が成功した後も `WellFormed`（PR 一意性を含む）が成り立つ。 -/
theorem pr_uniqueness_accepts_link {pool p' : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch}
    {k : task_key.TaskKey} {pr : pr_number.PrNumber} {r} (h : WellFormed pool e)
    (hx : task_ops.link_pr_to_task pool k pr = ok (r, p')) : WellFormed p' e :=
  wf_link_pr_to_task h hx

/-- 定理 7（拒否・観測の新規作成）：別のアクティブなタスクが持つ PR を伴う新規作成は、必ず
`Err IssueAlreadyOwned`（先に走る Issue 検査）か `Err PrAlreadyLinked` を返し、プールを変更しない（全正当性）。 -/
theorem pr_uniqueness_rejects_observation_new (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (obs : github_observation.GitHubObservation) (rp g now) (pr : pr_number.PrNumber)
    (hkey : obs.task_key = none) (hnew : findKey pool.tasks.val k = none)
    (hpr : obs.pr_number = some pr) (hconf : PrConflictWith pool pr none) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' =>
      (r = .Err .IssueAlreadyOwned ∨ r = .Err .PrAlreadyLinked) ∧ p' = pool ⦄ := by
  unfold merge_queue.apply_github_observation
  simp only [hkey]
  step with has_duplicate_task_key_spec as ⟨dup, hdup⟩
  simp only [hnew, Option.isSome_none] at hdup
  subst hdup
  simp only [Bool.false_eq_true, ↓reduceIte]
  split <;> simp only [bind_ok, Aeneas.Std.uncurry_apply_pair] <;>
  · step with task_new_nofail as ⟨t⟩
    step with has_active_issue_conflict_nofail as ⟨b1⟩
    split
    · simp
    · simp only [hpr]
      step with pr_conflict_true_spec (ign := none) (by simpa using hconf) as ⟨b2, hb2⟩
      simp [hb2]

/-- 定理 7（拒否・観測の新規作成、鋭い形）：既存のアクティブなタスクと Issue を共有しなければ、別のアクティブな
タスクが持つ PR を伴う新規作成は、必ず `Err PrAlreadyLinked` を返し、プールを変更しない（全正当性）。 -/
theorem pr_uniqueness_rejects_observation_new_exact (pool : repo_pool.RepoPool) (k : task_key.TaskKey)
    (obs : github_observation.GitHubObservation) (rp g now) (pr : pr_number.PrNumber)
    (hkey : obs.task_key = none) (hnew : findKey pool.tasks.val k = none)
    (hnoi : ¬ IssueConflictWith pool (rawIssues obs.linked_issues) none)
    (hpr : obs.pr_number = some pr) (hconf : PrConflictWith pool pr none) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' => r = .Err .PrAlreadyLinked ∧ p' = pool ⦄ := by
  unfold merge_queue.apply_github_observation
  simp only [hkey]
  step with has_duplicate_task_key_spec as ⟨dup, hdup⟩
  simp only [hnew, Option.isSome_none] at hdup
  subst hdup
  simp only [Bool.false_eq_true, ↓reduceIte]
  split <;> simp only [bind_ok, Aeneas.Std.uncurry_apply_pair] <;>
  · step with task_new_spec as ⟨t, htk, hls, hlm, hbs, hbd, hln, hpn, hst⟩
    have hnoi' : ¬ IssueConflictWith pool (nv (alloc.vec.Vec.deref t.linked_issues).val)
        ((none : Option Usize).map (·.val)) := by
      intro hc
      apply hnoi
      refine issueConflictWith_mono (by simpa using hc) ?_
      intro x hx
      obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
      exact List.mem_map.mpr ⟨y, by simpa [vec_deref_val] using (hlm y).mp (by simpa [vec_deref_val] using hy), rfl⟩
    step with issue_conflict_false_spec _ _ none hnoi' as ⟨b1, hb1⟩
    simp only [hb1, Bool.false_eq_true, ↓reduceIte, hpr]
    step with pr_conflict_true_spec (ign := none) (by simpa using hconf) as ⟨b2, hb2⟩
    simp [hb2]

/-- 定理 7（拒否・観測の既存タスク）：古い観測・Completed・適用不能のときは無視（`IgnoredOutcome`）し、それ以外は
必ず `Err IssueAlreadyOwned` か `Err PrAlreadyLinked` を返す。どちらでもプールを変更しない（全正当性）。 -/
theorem pr_uniqueness_rejects_observation_existing (pool : repo_pool.RepoPool) (k ek : task_key.TaskKey) (j : Nat)
    (obs : github_observation.GitHubObservation) (rp g now) (pr : pr_number.PrNumber)
    (hkey : obs.task_key = some ek) (hj : findKey pool.tasks.val ek = some j)
    (hpr : obs.pr_number = some pr) (hconf : PrConflictWith pool pr (some j)) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' =>
      p' = pool ∧ (r = .Err .IssueAlreadyOwned ∨ r = .Err .PrAlreadyLinked ∨ IgnoredOutcome ek r) ⦄ := by
  obtain ⟨hjl, hjk⟩ := findKey_some hj
  refine apply_github_observation_existing hkey hj (fun idx hidx => ?_)
  subst hidx
  have hign : ∀ r p', p' = pool ∧ IgnoredOutcome pool.tasks.val[idx.val].key r →
      p' = pool ∧ (r = .Err .IssueAlreadyOwned ∨ r = .Err .PrAlreadyLinked ∨ IgnoredOutcome ek r) :=
    fun r p' hr => ⟨hr.1, Or.inr (Or.inr (hjk ▸ hr.2))⟩
  have hc : PrConflictWith pool pr ((some idx).map (·.val)) := by simpa using hconf
  observation_ignore_prefix hign
  step as ⟨b3, hb3⟩
  split <;> (first | simp only [bind_ok] | step with normalize_issue_list_nofail as ⟨nl⟩) <;>
  · step as ⟨b4, hb4⟩
    split
    · simp only [hpr]
      step with pr_conflict_true_spec hc as ⟨b6, hb6⟩
      simp [hb6]
    · step with has_active_issue_conflict_nofail as ⟨b5⟩
      split
      · simp
      · simp only [hpr]
        step with pr_conflict_true_spec hc as ⟨b6, hb6⟩
        simp [hb6]

/-- 定理 7（拒否・観測の既存タスク、鋭い形）：Issue 衝突がなければ、結果は `Err PrAlreadyLinked` か、古い観測・
Completed・適用不能のときの無視（`IgnoredOutcome`）のどちらかである。どちらでもプールを変更しない（全正当性）。 -/
theorem pr_uniqueness_rejects_observation_existing_exact (pool : repo_pool.RepoPool) (k ek : task_key.TaskKey)
    (j : Nat) (obs : github_observation.GitHubObservation) (rp g now) (pr : pr_number.PrNumber)
    (hkey : obs.task_key = some ek) (hj : findKey pool.tasks.val ek = some j)
    (hnoi : ¬ IssueConflictWith pool (rawIssues obs.linked_issues) (some j))
    (hpr : obs.pr_number = some pr) (hconf : PrConflictWith pool pr (some j)) :
    merge_queue.apply_github_observation pool k obs rp g now ⦃ r p' =>
      p' = pool ∧ (r = .Err .PrAlreadyLinked ∨ IgnoredOutcome ek r) ⦄ := by
  obtain ⟨hjl, hjk⟩ := findKey_some hj
  refine apply_github_observation_existing hkey hj (fun idx hidx => ?_)
  subst hidx
  have hign : ∀ r p', p' = pool ∧ IgnoredOutcome pool.tasks.val[idx.val].key r →
      p' = pool ∧ (r = .Err .PrAlreadyLinked ∨ IgnoredOutcome ek r) :=
    fun r p' hr => ⟨hr.1, Or.inr (hjk ▸ hr.2)⟩
  have hc : PrConflictWith pool pr ((some idx).map (·.val)) := by simpa using hconf
  observation_ignore_prefix hign
  step as ⟨b3, hb3⟩
  split
  · simp only [bind_ok]
    step as ⟨b4, hb4⟩
    have hb4' : b4 = true := by simpa using hb4
    subst hb4'
    simp only [↓reduceIte, hpr]
    step with pr_conflict_true_spec hc as ⟨b6, hb6⟩
    simp [hb6]
  · step with normalize_issue_list_spec as ⟨nl, hnls, hnlm⟩
    step as ⟨b4, hb4⟩
    split
    · simp only [hpr]
      step with pr_conflict_true_spec hc as ⟨b6, hb6⟩
      simp [hb6]
    · have hnoi' : ¬ IssueConflictWith pool (nv (alloc.vec.Vec.deref nl).val) ((some idx).map (·.val)) := by
        rw [vec_deref_val]
        intro hc'
        apply hnoi
        refine issueConflictWith_mono (by simpa using hc') ?_
        intro x hx
        obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
        exact List.mem_map.mpr ⟨y, by simpa [vec_deref_val] using (hnlm y).mp hy, rfl⟩
      step with issue_conflict_false_spec _ _ (some idx) hnoi' as ⟨b5, hb5⟩
      simp only [hb5, Bool.false_eq_true, ↓reduceIte, hpr]
      step with pr_conflict_true_spec hc as ⟨b6, hb6⟩
      simp [hb6]

end WorkstealDomainProofs

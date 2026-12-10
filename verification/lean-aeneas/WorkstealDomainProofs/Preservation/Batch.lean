import WorkstealDomainProofs.Preservation.Assign

/-! 一括割当（`schedule_and_steal`）の保存。

ループは 1 歩ごとに `schedule_next` と `steal_task` を呼ぶ。どちらも `WellFormed` を保存する（#21）ので、
ループ不変条件は `WellFormed` そのものになる。プールが歩みごとに変わるため、停止性の測度にはスロット数が
変わらないこと（`BatchFrame`）を使う。途中で `Err` を返す分岐も、それまでに変更したプールを返す。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 割当系の遷移の枠：スロット数・`max_workers`・各タスクの未解決依存を変えず、epoch を減らさない。 -/
structure BatchFrame (p p' : repo_pool.RepoPool) (e e' : fencing_epoch.FencingEpoch) : Prop where
  slots_len : p'.slots.val.length = p.slots.val.length
  mw : p'.max_workers = p.max_workers
  epoch_le : e.val ≤ e'.val
  blocked : p'.tasks.val.map (·.blocked_by_issues) = p.tasks.val.map (·.blocked_by_issues)

theorem BatchFrame.refl (p : repo_pool.RepoPool) (e : fencing_epoch.FencingEpoch) : BatchFrame p p e e :=
  ⟨rfl, rfl, Nat.le_refl _, rfl⟩

theorem BatchFrame.trans {p q r : repo_pool.RepoPool} {e f g : fencing_epoch.FencingEpoch}
    (h1 : BatchFrame p q e f) (h2 : BatchFrame q r f g) : BatchFrame p r e g :=
  ⟨h2.slots_len.trans h1.slots_len, h2.mw.trans h1.mw, Nat.le_trans h1.epoch_le h2.epoch_le,
    h2.blocked.trans h1.blocked⟩

theorem assign_frame {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {si ti : Usize} {now r}
    (hx : scheduling.assign_task_to_slot p si ti e now = ok (r, p', e')) : BatchFrame p p' e e' := by
  unfold scheduling.assign_task_to_slot at hx
  pstep hx as rr hrr
  pstep hx as cf hcf
  cases cf with
  | Break res =>
    simp only at hx
    pfinish hx
    obtain ⟨-, rfl, rfl⟩ := hx
    exact BatchFrame.refl p e
  | Continue val =>
    simp only at hx
    have hnext : e.val < val.val := by
      rcases FencingEpoch.fencing_epoch_checked_next_monotonic e with ⟨n, hn, hlt⟩ | hn
      · rw [hn, ok_eq_ok_iff] at hrr
        subst hrr
        simp [core.result.Result.Insts.CoreOpsTry.branch] at hcf
        subst hcf
        exact hlt
      · rw [hn, ok_eq_ok_iff] at hrr
        subst hrr
        simp [core.result.Result.Insts.CoreOpsTry.branch] at hcf
    pidx hx as hsi0
    pidx hx as hti0
    pstep hx as a ha
    pstep hx as rs hrs
    pstep hx as gpq hgpq
    pstep hx as v hv
    have hvlen : v.val.length = p.slots.val.length := by
      have := congrArg List.length (assign_task_to_slot_loop_core _ _ _ hv); simpa using this
    pmut hx
    pstep hx as l hl
    pmut hx; pmut hx; pmut hx
    pstep hx as o0 ho0
    pstep hx as o1 ho1
    pstep hx as o2 ho2
    split at hx <;>
    · pstep hx as o3 ho3
      simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, rfl⟩ := hx
      refine ⟨by simp [alloc.vec.Vec.set_val_eq, hvlen], rfl, Nat.le_of_lt hnext, ?_⟩
      simp only [alloc.vec.Vec.set_val_eq]
      exact map_set_of_eq _ _ _ _ (fun _ => rfl)

theorem schedule_next_frame {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (hx : scheduling.schedule_next p w hb gp e now = ok (r, p', e')) : BatchFrame p p' e e' := by
  unfold scheduling.schedule_next at hx
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, rfl⟩ := hx; exact BatchFrame.refl _ _)
    | exact assign_frame hx
    | (split at hx)
    | (pstep hx as x hx'))

theorem steal_task_frame {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {w hb gp now r}
    (hx : scheduling.steal_task p w hb gp e now = ok (r, p', e')) : BatchFrame p p' e e' := by
  unfold scheduling.steal_task at hx
  repeat' (first
    | (simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx; obtain ⟨-, rfl, rfl⟩ := hx; exact BatchFrame.refl _ _)
    | exact assign_frame hx
    | (split at hx)
    | (pstep hx as x hx'))

theorem wf_schedule_and_steal_loop (p : repo_pool.RepoPool) (hb gp) (e : fencing_epoch.FencingEpoch) (now total)
    (i : Usize) (h : WellFormed p e) {r p' e'}
    (hx : scheduling.schedule_and_steal_loop p hb gp e now total i = ok (r, p', e')) :
    WellFormed p' e' ∧ BatchFrame p p' e e' := by
  unfold scheduling.schedule_and_steal_loop at hx
  dsimp only at hx
  split at hx
  · pstep hx as bc hbc
    pstep hx as cap hcap
    split at hx
    · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
      obtain ⟨-, rfl, rfl⟩ := hx
      exact ⟨h, BatchFrame.refl _ _⟩
    pidx hx as hii
    pstep hx as b hb0
    split at hx
    · pstep hx as ⟨r1, p1, e1⟩ hs1
      have h1 := wf_schedule_next h hs1
      have f1 := schedule_next_frame hs1
      have hl1 := f1.slots_len
      pstep hx as cf hcf
      cases cf with
      | Continue val =>
        simp only at hx
        pstep hx as b1 hb1
        pstep hx as t1 ht1
        split at hx
        · pstep hx as i4 hi4
          have hi4' := uadd_eq_ok hi4
          obtain ⟨h2, f2⟩ := wf_schedule_and_steal_loop p1 hb gp e1 now t1 i4 h1 hx
          exact ⟨h2, f1.trans f2⟩
        · pstep hx as bc1 hbc1
          pstep hx as cap1 hcap1
          split at hx
          · pstep hx as ⟨r2, p2, e2⟩ hs2
            have h2 := wf_steal_task h1 hs2
            have f2 := steal_task_frame hs2
            have hl2 := f2.slots_len
            pstep hx as cf1 hcf1
            cases cf1 with
            | Continue val1 =>
              simp only at hx
              pstep hx as t2 ht2
              pstep hx as i6 hi6
              have hi6' := uadd_eq_ok hi6
              obtain ⟨h3, f3⟩ := wf_schedule_and_steal_loop p2 hb gp e2 now t2 i6 h2 hx
              exact ⟨h3, (f1.trans f2).trans f3⟩
            | Break res =>
              simp only at hx
              pfinish hx
              obtain ⟨-, rfl, rfl⟩ := hx
              exact ⟨h2, f1.trans f2⟩
          · pstep hx as i6 hi6
            have hi6' := uadd_eq_ok hi6
            obtain ⟨h2, f2⟩ := wf_schedule_and_steal_loop p1 hb gp e1 now t1 i6 h1 hx
            exact ⟨h2, f1.trans f2⟩
      | Break res =>
        simp only at hx
        pfinish hx
        obtain ⟨-, rfl, rfl⟩ := hx
        exact ⟨h1, f1⟩
    · pstep hx as i4 hi4
      have hi4' := uadd_eq_ok hi4
      exact wf_schedule_and_steal_loop p hb gp e now total i4 h hx
  · simp only [ok_eq_ok_iff, Prod.mk.injEq] at hx
    obtain ⟨-, rfl, rfl⟩ := hx
    exact ⟨h, BatchFrame.refl _ _⟩
termination_by p.slots.val.length - i.val
decreasing_by all_goals scalar_tac

theorem wf_schedule_and_steal_frame {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    {hb gp now r} (h : WellFormed p e) (hx : scheduling.schedule_and_steal p hb gp e now = ok (r, p', e')) :
    WellFormed p' e' ∧ BatchFrame p p' e e' := by
  unfold scheduling.schedule_and_steal at hx
  repeat' (first
    | (pfinish hx; obtain ⟨-, rfl, rfl⟩ := hx; exact ⟨h, BatchFrame.refl _ _⟩)
    | (pstep hx as t ht; exact wf_schedule_and_steal_loop p hb gp e now t 0#usize h hx)
    | (split at hx)
    | (pstep hx as x hx'))

theorem wf_schedule_and_steal {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {hb gp now r}
    (h : WellFormed p e) (hx : scheduling.schedule_and_steal p hb gp e now = ok (r, p', e')) : WellFormed p' e' :=
  (wf_schedule_and_steal_frame h hx).1

/-- 一括割当は `next_epoch` を減らさない。 -/
theorem schedule_and_steal_epoch_le {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} {hb gp now r}
    (h : WellFormed p e) (hx : scheduling.schedule_and_steal p hb gp e now = ok (r, p', e')) : e.val ≤ e'.val :=
  (wf_schedule_and_steal_frame h hx).2.epoch_le

end WorkstealDomainProofs

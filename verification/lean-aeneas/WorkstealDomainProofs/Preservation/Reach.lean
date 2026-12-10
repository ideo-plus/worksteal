import WorkstealDomainProofs.Preservation.Step
import WorkstealDomainProofs.Preservation.Heartbeat
import WorkstealDomainProofs.Preservation.Batch
import WorkstealDomainProofs.Preservation.Sync

/-! 公開 27 遷移（基本 24 遷移と複合 3 遷移）の成功ステップ `Step` と、到達可能性 `Reachable`。

前提：Shell は公開 27 遷移以外で `RepoPool` のフィールド（Rust 上すべて `pub`）を書き換えない。`Reachable` は
この前提の下で、`RepoPool::new` から公開 27 遷移の成功ステップだけで到達できる状態を表す。

`next_epoch` は `SchedulerState` の全プールで共有される。あるプールの割当で epoch が進むと、ほかのプールは
自身の遷移を経ずに、より大きい `next_epoch` の下に置かれる。`bump` はこれを表す。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 公開 27 遷移の成功ステップ（`ok` で返った遷移だけを数える）。

`ok` は抽出モデルの外側の `ok`（パニックや容量超過による `fail` でないこと）を指し、Rust の `Ok` とは区別する。
外側の `ok` の中身が Rust のドメインエラーである場合（例：`schedule_and_steal` が `EpochOverflow` で元の状態・割当なしを
返す場合）も、返された状態への歩みとして含める。保存証明はこれらの場合も網羅する。 -/
inductive Step : repo_pool.RepoPool → fencing_epoch.FencingEpoch → repo_pool.RepoPool →
    fencing_epoch.FencingEpoch → Prop
  | basic {p e p' e'} : BasicStep p e p' e' → Step p e p' e'
  | apply_github_observation {p p' e k obs rp g now r} :
      merge_queue.apply_github_observation p k obs rp g now = ok (r, p') → Step p e p' e
  | schedule_and_steal {p p' e e' hb gp now r} :
      scheduling.schedule_and_steal p hb gp e now = ok (r, p', e') → Step p e p' e'
  | evaluate_heartbeat {p p' e w sig hbp rp now r} :
      scheduling.evaluate_heartbeat p w sig hbp rp now = ok (r, p') → Step p e p' e

/-- 公開 27 遷移はすべて `WellFormed` を保存する。 -/
theorem wellFormed_step {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (hs : Step p e p' e') : WellFormed p' e' := by
  cases hs with
  | basic hb => exact wellFormed_basicStep h hb
  | apply_github_observation hx => exact wf_apply_github_observation h hx
  | schedule_and_steal hx => exact wf_schedule_and_steal h hx
  | evaluate_heartbeat hx => exact wf_evaluate_heartbeat h hx

/-- `next_epoch` が大きくなっても `WellFormed` は保たれる（有効リースの epoch はすべて小さいまま）。 -/
theorem wellFormed_mono_epoch {p : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} (h : WellFormed p e)
    (hle : e.val ≤ e'.val) : WellFormed p e' :=
  { h with epochs_lt_next := fun t ht l hl => Nat.lt_of_lt_of_le (h.epochs_lt_next t ht l hl) hle }

theorem basicStep_epoch_le {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (hs : BasicStep p e p' e') : e.val ≤ e'.val := by
  cases hs with
  | schedule_next hx => exact (schedule_next_frame hx).epoch_le
  | steal_task hx => exact (steal_task_frame hx).epoch_le
  | _ => exact Nat.le_refl _

/-- 公開 27 遷移は `next_epoch` を減らさない。 -/
theorem step_epoch_le {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch} (h : WellFormed p e)
    (hs : Step p e p' e') : e.val ≤ e'.val := by
  cases hs with
  | basic hb => exact basicStep_epoch_le hb
  | apply_github_observation _ => exact Nat.le_refl _
  | schedule_and_steal hx => exact schedule_and_steal_epoch_le h hx
  | evaluate_heartbeat _ => exact Nat.le_refl _

/-- 到達可能な `(プール, next_epoch)`。前提：Shell は公開 27 遷移以外で `RepoPool` のフィールドを書き換えない。 -/
inductive Reachable : repo_pool.RepoPool → fencing_epoch.FencingEpoch → Prop
  | init {rk mw e p} : repo_pool.RepoPool.new rk mw = ok p → Reachable p e
  | step {p e p' e'} : Reachable p e → Step p e p' e' → Reachable p' e'
  | bump {p e e'} : Reachable p e → e.val ≤ e'.val → Reachable p e'

/-- 到達可能な状態はすべて `WellFormed` を満たす。 -/
theorem reachable_wellFormed {p : repo_pool.RepoPool} {e : fencing_epoch.FencingEpoch} (hr : Reachable p e) :
    WellFormed p e := by
  induction hr with
  | @init rk mw e p hx => exact spec_of_eq_ok (P := fun q => WellFormed q e) (wellFormed_new rk mw e) hx
  | step _ hs ih => exact wellFormed_step ih hs
  | bump _ hle ih => exact wellFormed_mono_epoch ih hle

end WorkstealDomainProofs

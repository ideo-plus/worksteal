import WorkstealDomainProofs.Preservation.Frame
import WorkstealDomainProofs.Preservation.TaskOps
import WorkstealDomainProofs.Preservation.Loops
import WorkstealDomainProofs.Preservation.Pool
import WorkstealDomainProofs.Preservation.Release
import WorkstealDomainProofs.Preservation.Assign
import WorkstealDomainProofs.Preservation.Reload
import WorkstealDomainProofs.Preservation.Enqueue
import WorkstealDomainProofs.Preservation.Escalate

/-! 基本遷移（公開 29 遷移のうち複合 3 遷移を除く 26 遷移）の成功ステップと、その `WellFormed` 保存。

`next_epoch` を進めるのは `schedule_next` と `steal_task` だけである。複合 3 遷移（`apply_github_observation`・
`schedule_and_steal`・`evaluate_heartbeat`）と到達可能性は #22 で扱う。

前提：Shell は公開 29 遷移以外で `RepoPool` のフィールド（Rust 上すべて `pub`）を直接書き換えない。「公開 29 遷移」は
この前提の下での数え方であり、#22 の `Reachable` の定義で前提として明記し、段 3 の境界検査で強制するかを決める。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

/-- 基本遷移のステップ（Lean の評価が `ok` で返った遷移だけを数える）。

`ok (r, p')` の `r` はドメインの結果で、`Err DuplicateTaskKey` のような内側のエラーで返ったステップも含む。
したがって `BasicStep` は「Rust が操作を受理した」ことの証拠ではなく、受理・拒否を問わず遷移後のプール `p'` が
`WellFormed` を保つことを述べるための関係である。 -/
inductive BasicStep : repo_pool.RepoPool → fencing_epoch.FencingEpoch → repo_pool.RepoPool →
    fencing_epoch.FencingEpoch → Prop
  | enqueue_task {p p' e k l par b pri r} :
      task_ops.enqueue_task p k l par b pri = ok (r, p') → BasicStep p e p' e
  | link_pr_to_task {p p' e k pr r} : task_ops.link_pr_to_task p k pr = ok (r, p') → BasicStep p e p' e
  | exclude_task {p p' e k b r} : task_ops.exclude_task p k b = ok (r, p') → BasicStep p e p' e
  | unexclude_task {p p' e k b r} : task_ops.unexclude_task p k b = ok (r, p') → BasicStep p e p' e
  | reprioritize_task {p p' e k pri r} : task_ops.reprioritize_task p k pri = ok (r, p') → BasicStep p e p' e
  | set_pool_paused {p p' e b o} : task_ops.set_pool_paused p b = ok (o, p') → BasicStep p e p' e
  | pause_repo {p p' e o} : task_ops.pause_repo p = ok (o, p') → BasicStep p e p' e
  | resume_repo {p p' e o} : task_ops.resume_repo p = ok (o, p') → BasicStep p e p' e
  | complete_awaiting_task_manually {p p' e k r} :
      task_ops.complete_awaiting_task_manually p k = ok (r, p') → BasicStep p e p' e
  | recover_escalated_task {p p' e k r} : task_ops.recover_escalated_task p k = ok (r, p') → BasicStep p e p' e
  | escalate_task {p p' e k c r} : task_ops.escalate_task p k c = ok (r, p') → BasicStep p e p' e
  | complete_escalated_task {p p' e k r} : task_ops.complete_escalated_task p k = ok (r, p') → BasicStep p e p' e
  | verify_merged_issue_closures {p p' e k closed g now r} :
      task_ops.verify_merged_issue_closures p k closed g now = ok (r, p') → BasicStep p e p' e
  | tick_cooldown {p p' e now o} : task_ops.tick_cooldown p now = ok (o, p') → BasicStep p e p' e
  | promote_stale_prs {p p' e thr now o} : task_ops.promote_stale_prs p thr now = ok (o, p') → BasicStep p e p' e
  | verify_fencing_and_complete {p p' e k ep closed now r} :
      fencing.verify_fencing_and_complete p k ep closed now = ok (r, p') → BasicStep p e p' e
  | verify_fencing_and_update_status {p p' e k ep now r} :
      fencing.verify_fencing_and_update_status p k ep now = ok (r, p') → BasicStep p e p' e
  | on_merge_queue_entered {p p' e pr obs r} :
      merge_queue.on_merge_queue_entered p pr obs = ok (r, p') → BasicStep p e p' e
  | on_merge_queue_merged {p p' e pr closed now r} :
      merge_queue.on_merge_queue_merged p pr closed now = ok (r, p') → BasicStep p e p' e
  | on_merge_queue_ejected {p p' e pr reason rp now r} :
      merge_queue.on_merge_queue_ejected p pr reason rp now = ok (r, p') → BasicStep p e p' e
  | schedule_next {p p' e e' w hb gp now r} :
      scheduling.schedule_next p w hb gp e now = ok (r, p', e') → BasicStep p e p' e'
  | steal_task {p p' e e' w hb gp now r} :
      scheduling.steal_task p w hb gp e now = ok (r, p', e') → BasicStep p e p' e'
  | register_worker {p p' e w r} : repo_pool.RepoPool.register_worker p w = ok (r, p') → BasicStep p e p' e
  | recover_faulted_worker {p p' e w r} :
      repo_pool.RepoPool.recover_faulted_worker p w = ok (r, p') → BasicStep p e p' e
  | enqueue_local_task {p p' e w k r} :
      repo_pool.RepoPool.enqueue_local_task p w k = ok (r, p') → BasicStep p e p' e
  | apply_max_workers_reload {p p' e m r} :
      decision.apply_max_workers_reload p m = ok (r, p') → BasicStep p e p' e

/-- 26 の基本遷移はすべて `WellFormed` を保存する。 -/
theorem wellFormed_basicStep {p p' : repo_pool.RepoPool} {e e' : fencing_epoch.FencingEpoch}
    (h : WellFormed p e) (hs : BasicStep p e p' e') : WellFormed p' e' := by
  cases hs with
  | enqueue_task hx => exact wf_enqueue_task h hx
  | link_pr_to_task hx => exact wf_link_pr_to_task h hx
  | exclude_task hx => exact wf_exclude_task h hx
  | unexclude_task hx => exact wf_unexclude_task h hx
  | reprioritize_task hx => exact wf_reprioritize_task h hx
  | set_pool_paused hx => exact wf_set_pool_paused h hx
  | pause_repo hx => exact wf_pause_repo h hx
  | resume_repo hx => exact wf_resume_repo h hx
  | complete_awaiting_task_manually hx => exact wf_complete_awaiting_task_manually h hx
  | recover_escalated_task hx => exact wf_recover_escalated_task h hx
  | escalate_task hx => exact wf_escalate_task h hx
  | complete_escalated_task hx => exact wf_complete_escalated_task h hx
  | verify_merged_issue_closures hx => exact wf_verify_merged_issue_closures h hx
  | tick_cooldown hx => exact wf_tick_cooldown h hx
  | promote_stale_prs hx => exact wf_promote_stale_prs h hx
  | verify_fencing_and_complete hx => exact wf_verify_fencing_and_complete h hx
  | verify_fencing_and_update_status hx => exact wf_verify_fencing_and_update_status h hx
  | on_merge_queue_entered hx => exact wf_on_merge_queue_entered h hx
  | on_merge_queue_merged hx => exact wf_on_merge_queue_merged h hx
  | on_merge_queue_ejected hx => exact wf_on_merge_queue_ejected h hx
  | schedule_next hx => exact wf_schedule_next h hx
  | steal_task hx => exact wf_steal_task h hx
  | register_worker hx => exact wf_register_worker h hx
  | recover_faulted_worker hx => exact wf_recover_faulted_worker h hx
  | enqueue_local_task hx => exact wf_enqueue_local_task h hx
  | apply_max_workers_reload hx => exact wf_apply_max_workers_reload h hx

end WorkstealDomainProofs

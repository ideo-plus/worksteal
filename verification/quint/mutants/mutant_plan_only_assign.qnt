// -*- mode: Quint; -*-
// Mutant 13: Breaks `planOnlyNoEpochIssuedInv` by assigning a task (issuing a fencing
// epoch) while observe mode holds the plan-only flag.

module mutant_plan_only_assign {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyAssignWhileObserving(wId: W::WorkerId, key: W::TaskKey): bool = all {
    W::WORKERS.contains(wId),
    W::tasks.keys().contains(key),
    W::observe_mode,
    {
      val w = W::workers.get(wId)
      val t = W::tasks.get(key)
      val newEp = W::next_epoch + 1
      all {
        w.status == W::WorkerIdle,
        t.state == W::Queued,
        t.repo == w.repo,
        // BUG: omits the `not(W::dry_run)` guard of assignTask
        W::next_epoch' = newEp,
        W::tasks' = W::tasks.put(key, {
          ...t,
          state: W::Assigned,
          active_lease: W::Some({ worker: wId, epoch: newEp, effective_activity_at: W::now, idle_observed_at: W::None }),
          last_worker: W::Some(wId),
          last_epoch: newEp,
        }),
        W::workers' = W::workers.put(wId, { ...w, status: W::WorkerBusy, current_task: W::Some(key) }),
        W::ghost' = W::ghost,
        W::repo_configs' = W::repo_configs,
        W::global_paused' = W::global_paused,
        W::dry_run' = W::dry_run,
        W::observe_mode' = W::observe_mode,
        W::host_res' = W::host_res,
        W::github' = W::github,
        W::now' = W::now,
        W::metrics' = W::metrics,
      }
    }
  }

  action step: bool = any {
    W::setObserveMode(true),
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
    buggyAssignWhileObserving(1, 1),
  }

  val targetInv: bool = W::planOnlyNoEpochIssuedInv
}

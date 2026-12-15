// -*- mode: Quint; -*-
// Mutant 14: Breaks `planOnlyNoNewLeaseInv` by handing a previously assigned task over to a
// new worker under a new lease while observe mode holds the plan-only flag. The epoch counter
// is left untouched, so only the lease snapshot taken at mode entry can catch it.

module mutant_plan_only_steal {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyStealWhileObserving(newWId: W::WorkerId, key: W::TaskKey): bool = all {
    W::WORKERS.contains(newWId),
    W::tasks.keys().contains(key),
    W::observe_mode,
    {
      val w = W::workers.get(newWId)
      val t = W::tasks.get(key)
      all {
        w.status == W::WorkerIdle,
        t.state == W::Queued,
        t.repo == w.repo,
        t.last_epoch > 0,
        // BUG: omits the `not(W::dry_run)` guard of stealTask (and reuses the counter value)
        W::next_epoch' = W::next_epoch,
        W::tasks' = W::tasks.put(key, {
          ...t,
          state: W::Assigned,
          active_lease: W::Some({ worker: newWId, epoch: W::next_epoch, effective_activity_at: W::now, idle_observed_at: W::None }),
          last_worker: W::Some(newWId),
        }),
        W::workers' = W::workers.put(newWId, { ...w, status: W::WorkerBusy, current_task: W::Some(key) }),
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
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
    W::assignTask(1, 1),
    W::heartbeatFastFail(1, W::OrcaErrored),
    W::advanceTime(30),
    W::cooldownExpire(1),
    W::setObserveMode(true),
    buggyStealWhileObserving(2, 1),
  }

  val targetInv: bool = W::planOnlyNoNewLeaseInv
}

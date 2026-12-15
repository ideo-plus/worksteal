// -*- mode: Quint; -*-
// Mutant 4: Breaks `blockedNeverAssignedInv` by assigning a Blocked task with unresolved external blockers.

module mutant_blocked_assigned {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyAssignBlocked(wId: W::WorkerId, key: W::TaskKey): bool = all {
    W::WORKERS.contains(wId),
    W::tasks.keys().contains(key),
    {
      val w = W::workers.get(wId)
      val t = W::tasks.get(key)
      val newEpoch = W::next_epoch + 1
      val newLease: W::Lease = {
        worker: wId,
        epoch: newEpoch,
        effective_activity_at: W::now,
        idle_observed_at: W::None,
      }
      all {
        w.status == W::WorkerIdle,
        t.repo == w.repo,
        // BUG: assigns even when t.state == Blocked!
        t.state == W::Blocked,
        W::next_epoch' = newEpoch,
        W::tasks' = W::tasks.put(key, {
          ...t,
          state: W::Assigned,
          active_lease: W::Some(newLease),
          last_epoch: newEpoch,
        }),
        W::workers' = W::workers.put(wId, {
          ...w,
          status: W::WorkerBusy,
          current_task: W::Some(key),
        }),
        W::repo_configs' = W::repo_configs,
        W::global_paused' = W::global_paused,
        W::dry_run' = W::dry_run,
        W::observe_mode' = W::observe_mode,
        W::host_res' = W::host_res,
        W::github' = W::github,
        W::now' = W::now,
        W::metrics' = W::metrics,
        W::ghost' = W::ghost,
      }
    }
  }

  action step: bool = any {
    // Issue 3 is blocked by Issue 1 in init.github
    W::enqueueTask(1, 1, Set(3), W::None, W::Normal, W::WtNoPrClean, true),
    buggyAssignBlocked(1, 1),
  }

  val targetInv: bool = W::blockedNeverAssignedInv
}

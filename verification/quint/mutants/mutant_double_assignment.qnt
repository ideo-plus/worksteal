// -*- mode: Quint; -*-
// Mutant 1: Breaks `noDoubleAssignmentInv` by assigning an already-Assigned task to a second Idle worker.

module mutant_double_assignment {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyAssignTask(wId: W::WorkerId, key: W::TaskKey): bool = all {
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
        // BUG: allows assigning even when t.state == Assigned!
        t.state == W::Queued or t.state == W::Assigned,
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

  action step: bool = {
    nondet k = Set(1, 2).oneOf()
    nondet w = Set(1, 2).oneOf()
    any {
      W::enqueueTask(k, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
      buggyAssignTask(w, k),
    }
  }

  val targetInv: bool = W::noDoubleAssignmentInv
}

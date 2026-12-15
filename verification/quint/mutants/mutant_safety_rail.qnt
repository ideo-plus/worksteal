// -*- mode: Quint; -*-
// Mutant 11: Breaks `safetyRailInv` by assigning a task while `global_paused` is true
// (caught genuinely via ghost `dispatch_snapshots`).

module mutant_safety_rail {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyAssignWhilePaused(wId: W::WorkerId, key: W::TaskKey): bool = all {
    W::WORKERS.contains(wId),
    W::tasks.keys().contains(key),
    W::global_paused,
    {
      val w = W::workers.get(wId)
      val t = W::tasks.get(key)
      val cfg = W::repo_configs.get(w.repo)
      val newEp = W::next_epoch + 1
      val newLease: W::Lease = {
        worker: wId,
        epoch: newEp,
        effective_activity_at: W::now,
        idle_observed_at: W::None,
      }
      all {
        w.status == W::WorkerIdle,
        t.state == W::Queued,
        t.repo == w.repo,
        // BUG: omits `not(W::global_paused)` guard!
        W::next_epoch' = newEp,
        W::tasks' = W::tasks.put(key, {
          ...t,
          state: W::Assigned,
          active_lease: W::Some(newLease),
          last_worker: W::Some(wId),
          last_epoch: newEp,
        }),
        W::workers' = W::workers.put(wId, {
          ...w,
          status: W::WorkerBusy,
          current_task: W::Some(key),
        }),
        W::ghost' = {
          ...W::ghost,
          dispatch_snapshots: W::ghost.dispatch_snapshots.union(Set({
            key: key,
            was_dry_run: W::dry_run,
            was_global_paused: W::global_paused,
            was_repo_paused: cfg.paused,
            host_ok: W::hostResourcesWithinLimits(W::host_res),
          })),
        },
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
    W::setGlobalPause(true),
    buggyAssignWhilePaused(1, 1),
  }

  val targetInv: bool = W::safetyRailInv
}

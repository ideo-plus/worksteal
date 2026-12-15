// -*- mode: Quint; -*-
// Mutant 10: Breaks `mergeQueueAndTerminalReleaseInv` by transitioning to InMergeQueue without releasing lease.

module mutant_merge_queue_release {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyEnterMergeQueueNoRelease(key: W::TaskKey): bool = all {
    W::tasks.keys().contains(key),
    {
      val t = W::tasks.get(key)
      all {
        t.state == W::Assigned,
        // BUG: transitions to InMergeQueue while keeping active_lease & worker Busy!
        W::tasks' = W::tasks.put(key, { ...t, state: W::InMergeQueue }),
        W::workers' = W::workers,
        W::repo_configs' = W::repo_configs,
        W::global_paused' = W::global_paused,
        W::dry_run' = W::dry_run,
        W::observe_mode' = W::observe_mode,
        W::host_res' = W::host_res,
        W::github' = W::github,
        W::next_epoch' = W::next_epoch,
        W::now' = W::now,
        W::metrics' = W::metrics,
        W::ghost' = W::ghost,
      }
    }
  }

  action step: bool = any {
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
    W::assignTask(1, 1),
    buggyEnterMergeQueueNoRelease(1),
  }

  val targetInv: bool = W::mergeQueueAndTerminalReleaseInv
}

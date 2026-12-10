// -*- mode: Quint; -*-
// Mutant 3: Breaks `staleEpochRejectedInv` by accepting completion reports with a stale epoch.

module mutant_stale_epoch {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyReportCompleteStale(wId: W::WorkerId, key: W::TaskKey, ep: W::Epoch): bool = all {
    W::WORKERS.contains(wId),
    W::tasks.keys().contains(key),
    {
      val t = W::tasks.get(key)
      val l = W::unwrapLease(t.active_lease)
      all {
        t.state == W::Assigned,
        t.active_lease != W::None,
        // BUG: accepts stale epoch (ep != l.epoch)!
        ep != l.epoch,
        W::tasks' = W::tasks.put(key, { ...t, state: W::Completed, active_lease: W::None }),
        W::workers' = W::releaseWorkerIfAssigned(W::workers, t.active_lease),
        W::metrics' = { ...W::metrics, stale_epoch_accepted: W::metrics.stale_epoch_accepted + 1 },
        W::repo_configs' = W::repo_configs,
        W::global_paused' = W::global_paused,
        W::dry_run' = W::dry_run,
        W::host_res' = W::host_res,
        W::github' = W::github,
        W::next_epoch' = W::next_epoch,
        W::now' = W::now,
      }
    }
  }

  action step: bool = any {
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
    W::assignTask(1, 1),
    buggyReportCompleteStale(1, 1, 0),
  }

  val targetInv: bool = W::staleEpochRejectedInv
}

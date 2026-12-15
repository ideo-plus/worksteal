// -*- mode: Quint; -*-
// Mutant 3: Breaks `staleEpochRejectedInv` by accepting completion reports with a stale epoch
// (no self-declared counter; caught genuinely via ghost `accepted_epoch_ops`).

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
        // BUG: accepts stale epoch (ep != l.epoch) and records the accepted op in ghost history!
        ep != l.epoch,
        W::tasks' = W::tasks.put(key, { ...t, state: W::Completed, active_lease: W::None, attempts: 0 }),
        W::workers' = W::releaseWorkerIfAssigned(W::workers, t.active_lease),
        W::ghost' = {
          ...W::ghost,
          accepted_epoch_ops: W::ghost.accepted_epoch_ops.union(Set({
            key: key,
            submitted_epoch: ep,
            lease_epoch: l.epoch,
          })),
        },
        W::metrics' = W::metrics,
        W::repo_configs' = W::repo_configs,
        W::global_paused' = W::global_paused,
        W::dry_run' = W::dry_run,
        W::observe_mode' = W::observe_mode,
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

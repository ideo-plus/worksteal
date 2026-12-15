// -*- mode: Quint; -*-
// Mutant 7: Breaks `prUniquenessInv` by attaching the same PR number to two distinct active tasks.

module mutant_pr_uniqueness {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyAttachPrDup(key: W::TaskKey, pr: W::PrId): bool = all {
    W::tasks.keys().contains(key),
    W::PRS.contains(pr),
    {
      val t = W::tasks.get(key)
      all {
        t.state == W::Assigned,
        // BUG: omits `hasPrConflict` check!
        W::tasks' = W::tasks.put(key, { ...t, pr_number: W::Some(pr) }),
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
    W::enqueueTask(2, 1, Set(6), W::None, W::Normal, W::WtNoPrClean, true),
    W::assignTask(1, 1),
    W::assignTask(2, 2),
    buggyAttachPrDup(1, 1),
    buggyAttachPrDup(2, 1),
  }

  val targetInv: bool = W::prUniquenessInv
}

// -*- mode: Quint; -*-
// Mutant 2: Breaks `repoWorkerCapInv` by allowing `reloadRepoConfig` to shrink `max_workers` below busy count.

module mutant_repo_worker_cap {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyReloadShrink(r: W::RepoId, new_max: int): bool = all {
    W::REPOS.contains(r),
    new_max >= 1,
    {
      val cfg = W::repo_configs.get(r)
      all {
        // BUG: omits `new_max >= W::repoBusyCount(W::workers, r)`!
        W::repo_configs' = W::repo_configs.put(r, { ...cfg, max_workers: new_max }),
        W::tasks' = W::tasks,
        W::workers' = W::workers,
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

  action step: bool = {
    nondet k = Set(1, 2).oneOf()
    nondet w = Set(1, 2).oneOf()
    any {
      W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
      W::enqueueTask(2, 1, Set(6), W::None, W::Normal, W::WtNoPrClean, true),
      W::assignTask(w, k),
      buggyReloadShrink(1, 1),
    }
  }

  val targetInv: bool = W::repoWorkerCapInv
}

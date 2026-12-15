// -*- mode: Quint; -*-
// Mutant 9: Breaks `noUnpushedDiffLossInv` by creating a new worktree and discarding unpushed local diffs
// (no self-declared counter; caught genuinely via task state & ghost `handover_snapshots`).

module mutant_unpushed_diff_loss {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyStealDropDiff(newWId: W::WorkerId, key: W::TaskKey): bool = all {
    W::WORKERS.contains(newWId),
    W::tasks.keys().contains(key),
    {
      val w = W::workers.get(newWId)
      val t = W::tasks.get(key)
      all {
        w.status == W::WorkerIdle,
        t.worktree_state == W::WtNoPrUnpushedDiff,
        not(t.unpushed_safe_4conds),
        // BUG: creates WtNewFromBase on unsafe unpushed diff instead of escalating!
        W::tasks' = W::tasks.put(key, {
          ...t,
          last_worktree_action: W::WtNewFromBase,
        }),
        W::ghost' = {
          ...W::ghost,
          handover_snapshots: W::ghost.handover_snapshots.union(Set({
            key: key,
            wt_state: t.worktree_state,
            wt_action: W::WtNewFromBase,
            safe4: t.unpushed_safe_4conds,
            policy: W::repo_configs.get(t.repo).unpushed_diff_policy,
          })),
        },
        W::metrics' = W::metrics,
        W::workers' = W::workers,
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
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrUnpushedDiff, false),
    buggyStealDropDiff(2, 1),
  }

  val targetInv: bool = W::noUnpushedDiffLossInv
}

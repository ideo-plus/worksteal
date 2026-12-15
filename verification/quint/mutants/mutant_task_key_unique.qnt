// -*- mode: Quint; -*-
// Mutant 12: Breaks `taskKeyUniqueInv` by overwriting an existing task entry with a mismatched surrogate key.

module mutant_task_key_unique {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyOverwriteTaskKey(existingKey: W::TaskKey, wrongKey: W::TaskKey): bool = all {
    W::tasks.keys().contains(existingKey),
    existingKey != wrongKey,
    {
      val t = W::tasks.get(existingKey)
      all {
        // BUG: stores a task with mismatched surrogate key under `existingKey`!
        W::tasks' = W::tasks.put(existingKey, { ...t, key: wrongKey }),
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
    buggyOverwriteTaskKey(1, 2),
  }

  val targetInv: bool = W::taskKeyUniqueInv
}

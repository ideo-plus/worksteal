// -*- mode: Quint; -*-
// Mutant 5: Breaks `poisonPillEscalatedInv` by returning a task to Queued even after attempts >= max_attempts.

module mutant_poison_pill {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyFailNoEscalate(wId: W::WorkerId): bool = all {
    W::WORKERS.contains(wId),
    {
      val w = W::workers.get(wId)
      val tk = W::unwrapTaskKey(w.current_task)
      all {
        w.status == W::WorkerBusy,
        w.current_task != W::None,
        W::tasks.keys().contains(tk),
        {
          val t = W::tasks.get(tk)
          all {
            W::workers' = W::workers.put(wId, {
              ...w,
              status: W::WorkerIdle,
              current_task: W::None,
            }),
            // BUG: always returns to Queued instead of Escalated when attempts >= max_attempts!
            W::tasks' = W::tasks.put(tk, {
              ...t,
              state: W::Queued,
              active_lease: W::None,
              attempts: t.attempts + 1,
            }),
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
    }
  }

  action step: bool = any {
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
    W::assignTask(1, 1),
    W::stealTask(1, 1, 1),
    buggyFailNoEscalate(1),
  }

  val targetInv: bool = W::poisonPillEscalatedInv
}

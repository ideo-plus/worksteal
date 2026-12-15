// -*- mode: Quint; -*-
// Mutant 16: Breaks `planHeadPerRepoInv` by emitting a second plan for the same repo in
// the same scheduling round (REQ-WS-002 allows only the head of each repo's queue).

module mutant_plan_head_twice {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyPlanAgain(wId: W::WorkerId, key: W::TaskKey): bool = all {
    W::dry_run,
    W::WORKERS.contains(wId),
    W::tasks.keys().contains(key),
    {
      val w = W::workers.get(wId)
      val t = W::tasks.get(key)
      all {
        w.status == W::WorkerIdle,
        t.state == W::Queued,
        t.repo == w.repo,
        // BUG: omits `not(W::repoAlreadyPlanned(W::ghost, w.repo))`
        W::ghost' = W::recordPlan(W::ghost, w.repo, wId, key, W::PlanAssign, 0),
        W::tasks' = W::tasks,
        W::workers' = W::workers,
        W::next_epoch' = W::next_epoch,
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
    W::enqueueTask(2, 1, Set(6), W::None, W::Normal, W::WtNoPrClean, true),
    W::setObserveMode(true),
    buggyPlanAgain(1, 1),
    buggyPlanAgain(2, 2),
  }

  val targetInv: bool = W::planHeadPerRepoInv
}

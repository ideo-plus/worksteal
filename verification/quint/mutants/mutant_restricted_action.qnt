// -*- mode: Quint; -*-
// Mutant 8: Breaks `noRestrictedAutoActionInv` by keeping a task Assigned instead of Escalated
// when a restricted action (ForcePush) is requested (no self-declared counter; caught via ghost `restricted_requested`).

module mutant_restricted_action {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyAutoForcePush(key: W::TaskKey): bool = all {
    W::tasks.keys().contains(key),
    {
      val t = W::tasks.get(key)
      all {
        t.state == W::Assigned,
        // BUG: records restricted action request but does NOT transition to Escalated or release lease!
        W::ghost' = {
          ...W::ghost,
          restricted_requested: W::ghost.restricted_requested.union(Set(key)),
        },
        W::tasks' = W::tasks,
        W::workers' = W::workers,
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
    buggyAutoForcePush(1),
  }

  val targetInv: bool = W::noRestrictedAutoActionInv
}

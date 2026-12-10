// -*- mode: Quint; -*-
// Mutant 8: Breaks `noRestrictedAutoActionInv` by auto-executing ForcePush instead of escalating.

module mutant_restricted_action {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyAutoForcePush(key: W::TaskKey): bool = all {
    W::tasks.keys().contains(key),
    // BUG: auto-executes ForcePush instead of transitioning to Escalated!
    W::metrics' = {
      ...W::metrics,
      restricted_auto_executions: W::metrics.restricted_auto_executions + 1,
    },
    W::tasks' = W::tasks,
    W::workers' = W::workers,
    W::repo_configs' = W::repo_configs,
    W::global_paused' = W::global_paused,
    W::dry_run' = W::dry_run,
    W::host_res' = W::host_res,
    W::github' = W::github,
    W::next_epoch' = W::next_epoch,
    W::now' = W::now,
  }

  action step: bool = any {
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
    buggyAutoForcePush(1),
  }

  val targetInv: bool = W::noRestrictedAutoActionInv
}

// -*- mode: Quint; -*-
// Mutant 15: Breaks `planOnlyNoStealEscalationInv` by applying the escalation branch of a
// steal decision (unsafe unpushed diff) while observe mode holds the plan-only flag.

module mutant_plan_only_steal_escalate {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyStealEscalateWhileObserving(newWId: W::WorkerId, key: W::TaskKey): bool = all {
    W::WORKERS.contains(newWId),
    W::tasks.keys().contains(key),
    W::observe_mode,
    {
      val w = W::workers.get(newWId)
      val t = W::tasks.get(key)
      all {
        w.status == W::WorkerIdle,
        t.state == W::Queued,
        t.repo == w.repo,
        t.last_epoch > 0,
        W::decideWorktreeAction(t, W::repo_configs.get(t.repo)) == W::None,
        // BUG: omits the `not(W::dry_run)` guard of stealTask's escalation branch
        W::tasks' = W::tasks.put(key, {
          ...t,
          state: W::Escalated,
          active_lease: W::None,
          escalated_reason: W::EscUnpushedDiffUnsafe,
        }),
        W::metrics' = { ...W::metrics, lieutenant_notifications: W::metrics.lieutenant_notifications + 1 },
        W::next_epoch' = W::next_epoch,
        W::workers' = W::workers,
        W::ghost' = W::ghost,
        W::repo_configs' = W::repo_configs,
        W::global_paused' = W::global_paused,
        W::dry_run' = W::dry_run,
        W::observe_mode' = W::observe_mode,
        W::host_res' = W::host_res,
        W::github' = W::github,
        W::now' = W::now,
      }
    }
  }

  action step: bool = any {
    W::enqueueTask(1, 1, Set(1), W::None, W::Normal, W::WtNoPrClean, true),
    W::assignTask(1, 1),
    W::updateWorktreeState(1, W::WtNoPrUnpushedDiff, false),
    W::heartbeatFastFail(1, W::OrcaErrored),
    W::advanceTime(30),
    W::cooldownExpire(1),
    W::setObserveMode(true),
    buggyStealEscalateWhileObserving(2, 1),
  }

  val targetInv: bool = W::planOnlyNoStealEscalationInv
}

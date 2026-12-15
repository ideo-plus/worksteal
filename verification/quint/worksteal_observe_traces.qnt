// -*- mode: Quint; -*-
// Scenario-restricted steps of `worksteal.qnt` for `quint run --mbt --out-itf` traces of
// observe mode (REQ-WS-038, SC-048) and of plan-only steal evaluation (REQ-WS-002).
// Every step is a real action of `worksteal`; only the menu of enabled branches and the sets
// their arguments are drawn from are narrowed so that a random run reaches the target. Every
// argument is a `nondet` named as in `worksteal::step`, so `mbt::nondetPicks` carries it. Each `*Stop` value is `inv and not(target)`: a reported
// violation is a trace that reaches the target (the final state also satisfies `inv`, which
// `worksteal.qnt` checks over the full `step` separately).
// Note: Identifier `invariant` is intentionally avoided throughout for Veil compatibility.

module worksteal_observe_traces {
  import worksteal.* from "./worksteal"

  // SC-048: empty initial state (no state DB), observe mode, an unowned open issue becomes a
  // Queued task, and its assignment is emitted as a plan only.
  action sc048Step: bool = any {
    {
      nondet o = Set(true).oneOf()
      setObserveMode(o)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      nondet r = Set(1).oneOf()
      nondet i1 = Set(1, 6).oneOf()
      nondet prio = Set(Normal).oneOf()
      enqueueTask(k, r, Set(i1), None, prio, WtNoPrClean, true)
    },
    beginPlanRound,
    {
      nondet w = Set(1, 2).oneOf()
      nondet k = TASK_KEYS.oneOf()
      dryRunEvaluate(w, k)
    },
    {
      nondet delta = Set(30).oneOf()
      advanceTime(delta)
    },
  }

  val sc048Reached: bool = and {
    observe_mode,
    // observe mode started from the empty state and the planned task was ingested during it
    ghost.plan_entry_tasks == Set(),
    ghost.plans.exists(p => not(ghost.plan_entry_tasks.contains(p.key))),
    next_epoch == 0,
    tasks.keys().forall(k => tasks.get(k).state != Assigned),
    ghost.plans.exists(p => p.kind == PlanAssign and tasks.get(p.key).state == Queued),
  }

  val sc048Stop: bool = inv and not(sc048Reached)

  // A task stolen back after a fast-fail, observed with its unpushed diff either safe
  // (handover branch) or unsafe (escalation branch), then evaluated in observe mode.
  action observeStealStep: bool = any {
    {
      nondet k = Set(1).oneOf()
      nondet r = Set(1).oneOf()
      nondet i1 = Set(1).oneOf()
      nondet prio = Set(Normal).oneOf()
      enqueueTask(k, r, Set(i1), None, prio, WtNoPrClean, true)
    },
    {
      nondet w = Set(1).oneOf()
      nondet k = Set(1).oneOf()
      assignTask(w, k)
    },
    {
      nondet k = Set(1).oneOf()
      nondet wt = Set(WtNoPrUnpushedDiff).oneOf()
      nondet safe4 = Set(true, false).oneOf()
      updateWorktreeState(k, wt, safe4)
    },
    {
      nondet w = Set(1).oneOf()
      nondet sig = Set(OrcaErrored).oneOf()
      heartbeatFastFail(w, sig)
    },
    {
      nondet delta = Set(30).oneOf()
      advanceTime(delta)
    },
    {
      nondet k = Set(1).oneOf()
      cooldownExpire(k)
    },
    {
      nondet o = Set(true).oneOf()
      setObserveMode(o)
    },
    beginPlanRound,
    {
      nondet newW = Set(2).oneOf()
      nondet k = Set(1).oneOf()
      all {
        tasks.keys().contains(k),
        tasks.get(k).last_worker != None,
        dryRunEvaluateSteal(newW, k, unwrapWorker(tasks.get(k).last_worker)),
      }
    },
  }

  val observeStealEscalateReached: bool = and {
    observe_mode,
    ghost.plans.exists(p => p.kind == PlanStealEscalate),
    tasks.get(1).state == Queued,
    metrics.lieutenant_notifications == 0,
  }

  val observeStealEscalateStop: bool = inv and not(observeStealEscalateReached)

  val observeStealHandoverReached: bool = and {
    observe_mode,
    ghost.plans.exists(p => p.kind == PlanStealHandover),
    tasks.get(1).state == Queued,
  }

  val observeStealHandoverStop: bool = inv and not(observeStealHandoverReached)
}

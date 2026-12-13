module delivery {
  type Phase = Unstarted | Authorized | Unknown | Accounting | Recorded
  type Check = Config | Agent | Pause | Resource | Model | Permission | Lease | Gate
  var d: { phase: Phase, denied: Set[Check], sends: int, attempts: int, sentWhileDenied: bool }

  action init = d' = { phase: Unstarted, denied: Set(), sends: 0, attempts: 0, sentWhileDenied: false }
  action revoke(c: Check): bool = d' = { ...d, denied: d.denied.union(Set(c)) }
  action authorize = all {
    d.phase == Unstarted, d.denied == Set(), d' = { ...d, phase: Authorized }
  }
  // The first externally observable start, ordered against revocation.
  action sendEffect = d' = { ...d, phase: Unknown, sends: d.sends + 1, attempts: d.attempts + 1,
                             sentWhileDenied: d.sentWhileDenied or d.denied != Set() }
  action attempt = all {
    d.phase == Authorized,
    if (d.denied == Set()) sendEffect else d' = { ...d, phase: Unstarted }
  }
  // Persistence fails, or succeeds and the owner crashes before the external call.
  action commitInterrupted(persisted: bool): bool = all {
    d.phase == Authorized, d.denied == Set(),
    d' = { ...d, phase: if (persisted) Unknown else Unstarted }
  }
  action restart = d' = { ...d, phase: if (d.phase == Authorized) Unstarted else d.phase }
  action reconcile(found: bool): bool = all {
    d.phase == Unknown, d' = { ...d, phase: if (found) Accounting else Unknown }
  }
  action record = all { d.phase == Accounting, d' = { ...d, phase: Recorded } }
  action step = any {
    authorize, attempt, commitInterrupted(true), commitInterrupted(false), restart, record, reconcile(true), reconcile(false),
    nondet c = Set(Config, Agent, Pause, Resource, Model, Permission, Lease, Gate).oneOf()
    revoke(c)
  }
  val safe = not(d.sentWhileDenied) and d.sends <= 1 and d.attempts == d.sends
}

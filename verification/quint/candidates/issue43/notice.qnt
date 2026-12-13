module notice {
  type Route = Missing | Original | OtherRepo | Replacement | Operations
  type Stage = Idle | Stopping | Pending | Delivered
  var n: { directory: Route, stored: Route, outbox: Route, stage: Stage, lastAttempt: Route }
  action init = n' = { directory: Original, stored: Missing, outbox: Missing,
                       stage: Idle, lastAttempt: Missing }
  action issue(known: bool): bool = all {
    n.stage == Idle, n.directory == Original,
    n' = { ...n, stage: Stopping, stored: if (known) Original else Missing }
  }
  action deleteRepo = n' = { ...n, directory: OtherRepo }
  action registerAgain = all { n.directory == OtherRepo, n' = { ...n, directory: Replacement } }
  action stopFailed(opsConfigured: bool): bool = all {
    n.stage == Stopping,
    val target = if (n.stored != Missing) n.stored else if (opsConfigured) Operations else Missing
    n' = { ...n, outbox: target, stage: Pending }
  }
  action notify(arrived: bool): bool = all {
    n.stage == Pending, n.outbox != Missing,
    n' = { ...n, lastAttempt: n.outbox, stage: if (arrived) Delivered else Pending }
  }
  action restart = n' = n
  action step = any { issue(true), issue(false), deleteRepo, registerAgain, restart,
                      stopFailed(true), stopFailed(false), notify(true), notify(false) }
  val safe = and {
    n.lastAttempt != Missing implies n.lastAttempt == (if (n.stored == Original) Original else Operations),
    n.stage == Delivered implies n.lastAttempt != Missing
  }
}

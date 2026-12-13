module notice_test {
  import notice.* from "./notice"
  run pinnedTest = init.then(issue(true)).then(deleteRepo).then(registerAgain).then(stopFailed(true))
    .then(notify(false)).expect(n.lastAttempt == Original).then(restart).then(notify(true))
    .expect(n.lastAttempt == Original and n.stage == Delivered)
  run missingTest = init.then(issue(false)).then(deleteRepo).then(stopFailed(false)).then(restart)
    .expect(n.stage == Pending and n.outbox == Missing and n.lastAttempt == Missing)
  run operationsTest = init.then(issue(false)).then(stopFailed(true)).then(restart).then(notify(true))
    .expect(n.stage == Delivered and n.lastAttempt == Operations)
  action lookupStep = any { step, all { n.stage == Pending, n.directory != Original,
    n' = { ...n, outbox: n.directory } } }
}

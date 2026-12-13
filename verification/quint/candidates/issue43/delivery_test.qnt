module delivery_test {
  import delivery.* from "./delivery"
  run configTest = init.then(authorize).then(revoke(Config)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0 and d.phase == Unstarted)
  run modelTest = init.then(authorize).then(revoke(Model)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0 and d.phase == Unstarted)
  run permissionTest = init.then(authorize).then(revoke(Permission)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0 and d.phase == Unstarted)
  run leaseTest = init.then(authorize).then(revoke(Lease)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0 and d.phase == Unstarted)
  run gateTest = init.then(authorize).then(revoke(Gate)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0 and d.phase == Unstarted)
  run agentTest = init.then(authorize).then(revoke(Agent)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0)
  run pauseTest = init.then(authorize).then(revoke(Pause)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0)
  run resourceTest = init.then(authorize).then(revoke(Resource)).then(attempt)
    .expect(d.sends == 0 and d.attempts == 0)
  run markerTest = init.then(authorize).then(commitInterrupted(false)).expect(d.sends == 0)
    .then(authorize).then(commitInterrupted(true)).then(restart).then(reconcile(false))
    .expect(d.sends == 0 and d.phase == Unknown)
  run recoveryTest = init.then(authorize).then(attempt).then(revoke(Gate)).then(restart)
    .then(reconcile(false)).then(reconcile(true)).then(restart).then(record)
    .expect(d.sends == 1 and d.phase == Recorded)
  run unstartedRestartTest = init.then(authorize).then(restart).expect(d.phase == Unstarted)
    .then(authorize).then(attempt).then(reconcile(true)).then(record)
    .expect(d.sends == 1 and d.phase == Recorded)
  action accountingRetryStep = any { step, all { d.phase == Accounting, sendEffect } }
  action staleStep = any { step, all { d.phase == Authorized, sendEffect } }
  action retryStep = any { step, all { d.phase == Unknown, sendEffect } }
}

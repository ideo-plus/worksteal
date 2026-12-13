module refetch_test {
  import refetch.* from "./refetch"
  run replayTest = init.then(receive(1)).then(restart).then(receive(1)).then(fetch(1))
    .then(receive(2)).then(respond).then(commitObservation(true)).expect(w.pending == Set(1, 2) and w.applied == 0)
    .then(fetch(2)).then(respond).then(restart).expect(w.pending == Set(1, 2))
    .then(fetch(2)).then(respond).then(commitObservation(false)).expect(w.pending == Set(1, 2))
    .then(fetch(2)).then(respond).then(commitObservation(true)).expect(w.applied == 2 and w.pending == Set(1))
    .then(fetch(1)).then(respond).then(commitObservation(true)).then(restart).then(receive(2))
    .expect(w.applied == 2 and w.pending == Set())
  action splitStep = any { step, all { w.seen == 0, w' = { ...w, seen: 1 } } }
  action staleStep = any { step, all { w.response > 0,
    w' = { ...w, applied: w.response, pending: Set(), response: 0 } } }
  action earlyStep = any { step, all { w.fetching > 0,
    w' = { ...w, fetching: 0, response: w.fetching, pending: w.pending.exclude(Set(w.fetching)) } } }
}

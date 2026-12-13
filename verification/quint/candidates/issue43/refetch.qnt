module refetch {
  // One target set (PR and Issue), two monotonically ordered deliveries.
  var w: { seen: int, pending: Set[int], fetching: int, response: int, applied: int }
  action init = w' = { seen: 0, pending: Set(), fetching: 0, response: 0, applied: 0 }
  action receive(id: int): bool = all {
    id >= 1, id <= 2, id <= w.seen + 1,
    if (id <= w.seen) w' = w else w' = { ...w, seen: id, pending: w.pending.union(Set(id)) }
  }
  action fetch(id: int): bool = all { w.pending.contains(id), w.fetching == 0, w.response == 0,
                                      w' = { ...w, fetching: id } }
  action respond = all { w.fetching > 0, w' = { ...w, fetching: 0, response: w.fetching } }
  // applied = lower bound of persisted freshness across ALL target elements.
  action commitObservation(complete: bool): bool = all {
    w.response > 0,
    if (complete and w.response == w.seen)
      w' = { ...w, applied: w.response, pending: w.pending.exclude(Set(w.response)), response: 0 }
    else if (w.applied >= w.response)
      w' = { ...w, pending: w.pending.exclude(Set(w.response)), response: 0 }
    else w' = { ...w, response: 0 }
  }
  action restart = w' = { ...w, fetching: 0, response: 0 }
  action step = any { receive(1), receive(2), fetch(1), fetch(2), respond,
                      commitObservation(true), commitObservation(false), restart }
  val safe = Set(1, 2).forall(id => (id <= w.seen and not(w.pending.contains(id))) implies w.applied >= id)
}

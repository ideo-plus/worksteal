module observation {
  type Issue = { repo: int, number: int, task: int }
  pure val a = { repo: 1, number: 11, task: 7 }
  pure val b = { repo: 1, number: 12, task: 7 }
  pure val foreign = { repo: 2, number: 11, task: 0 }
  pure val unavailable = { repo: 1, number: 99, task: 8 }
  pure val issues = Set(a,b,foreign,unavailable)
  type Job = CrossTask | BaselineB | FirstB | Mixed | LastB | SingleA | Foreign | Unavailable
  pure val jobs = Set(CrossTask,BaselineB,FirstB,Mixed,LastB,SingleA,Foreign,Unavailable)
  pure def targets(j: Job): Set[Issue] = match j {
    | CrossTask => Set(b,unavailable) | Mixed => Set(a,b) | SingleA => Set(a) | Foreign => Set(foreign)
    | Unavailable => Set(unavailable) | _ => Set(b)
  }
  pure def generation(j: Job): int = match j { | FirstB => 2 | Mixed => 3 | CrossTask => 3 | LastB => 4 | _ => 1 }
  pure def closed(j: Job, i: Issue): bool = not(Set(Mixed,CrossTask).contains(j) and i == b)
  type Phase = Assigned | InMergeQueue | AwaitingIssueClose | Completed
  type Fact = { stamp: int, closed: bool }
  var facts: Issue -> Fact
  var t: { phase: Phase, links: Set[Issue], worker: int, epoch: int, stopped: bool, excluded: bool,
           warned: Set[Issue] }
  var inbox: { seen: Set[Job], pending: Set[Job], fetching: Set[Job] }
  // Ghost state for conservation of the assignment and independent retirement.
  var audit: { original: Set[Issue], released: bool, high: Issue -> int, retired: Set[Job], by: Job }

  action setup(links: Set[Issue], phase: Phase): bool = all {
    facts' = issues.mapBy(_ => { stamp: 0, closed: false }),
    t' = { phase: phase, links: links, worker: if (phase == Assigned) 4 else 0,
           epoch: if (phase == Assigned) 9 else 0, stopped: false, excluded: false, warned: Set() },
    inbox' = { seen: Set(), pending: Set(), fetching: Set() },
    audit' = { original: links, released: phase != Assigned, high: issues.mapBy(_ => 0), retired: Set(), by: Mixed }
  }
  action init = any { setup(Set(a,b),Assigned), setup(Set(a),Assigned), setup(Set(a,b),InMergeQueue) }
  action receive(j: Job): bool = all {
    // In the single-issue fixture only SingleA concerns the assigned task.
    t.links.contains(b) or Set(SingleA,Foreign,Unavailable).contains(j),
    inbox' = if (inbox.seen.contains(j)) inbox else { ...inbox, seen: inbox.seen.union(Set(j)),
                                                      pending: inbox.pending.union(Set(j)) },
    facts' = facts, t' = t, audit' = audit
  }
  action fetch(j: Job): bool = all { inbox.pending.contains(j),
    inbox' = { ...inbox, fetching: inbox.fetching.union(Set(j)) }, facts' = facts, t' = t, audit' = audit }
  action restart = all { inbox' = { ...inbox, fetching: Set() }, facts' = facts, t' = t, audit' = audit }
  pure def allClosed(links: Set[Issue], f: Issue -> Fact): bool = links.forall(i => f.get(i).closed)
  type Variant = Correct | Partial | Stale | Sweep | Release | NoEvidence
  action response(j: Job, payload: Set[Issue], staleItems: Set[Issue], saved: bool, mode: Variant): bool = {
    val gen = generation(j)
    val requested = targets(j)
    val covered = requested.intersect(payload)
    val fresh = covered.exclude(staleItems).filter(i => i != unavailable and
      (mode == Stale or (facts.get(i).stamp <= gen and
        inbox.seen.forall(k => not(targets(k).contains(i)) or generation(k) <= gen))))
    val updated = issues.mapBy(i => if (saved and fresh.contains(i))
      { stamp: gen, closed: closed(j,i) } else facts.get(i))
    val evidence = requested.forall(i => updated.get(i).stamp >= gen)
    val done = saved and ((requested.subseteq(payload) and evidence) or mode == NoEvidence or
                 (mode == Partial and fresh.size() > 0))
    val remove = if (not(done)) Set() else if (mode == Sweep) inbox.pending else Set(j)
    val autoRelease = mode == Release and t.phase == Assigned and allClosed(t.links,updated)
    all {
      inbox.fetching.contains(j), payload.subseteq(requested),
      facts' = updated,
      inbox' = { ...inbox, fetching: inbox.fetching.exclude(Set(j)), pending: inbox.pending.exclude(remove) },
      t' = if (autoRelease) { ...t, phase: Completed, worker: 0, epoch: 0 }
           else if (t.phase == AwaitingIssueClose and allClosed(t.links,updated)) { ...t, phase: Completed } else t,
      audit' = { ...audit, retired: remove, by: j, high: issues.mapBy(i =>
        if (updated.get(i).stamp > audit.high.get(i)) updated.get(i).stamp else audit.high.get(i)) }
    }
  }
  action discardWrongToken(j: Job, token: Job, gen: int): bool = all {
    inbox.fetching.contains(j), token != j or gen != generation(j),
    inbox' = inbox, facts' = facts, t' = t, audit' = audit
  }
  action report(worker: int, epoch: int): bool = all {
    t.phase == Assigned, t.worker == worker, t.epoch == epoch,
    t' = { ...t, phase: if (allClosed(t.links,facts)) Completed else AwaitingIssueClose, worker: 0, epoch: 0 },
    facts' = facts, inbox' = inbox, audit' = { ...audit, released: true }
  }
  action mergePr = all { t.phase == InMergeQueue,
    t' = { ...t, phase: if (allClosed(t.links,facts)) Completed else AwaitingIssueClose },
    facts' = facts, inbox' = inbox, audit' = audit }
  action graceElapsed = all { t.phase == AwaitingIssueClose, t.warned == Set(),
    t' = { ...t, warned: t.links.filter(i => not(facts.get(i).closed)) },
    facts' = facts, inbox' = inbox, audit' = audit }
  action advance(v: Variant): bool = {
    nondet j = jobs.oneOf()
    any { receive(j), fetch(j), discardWrongToken(j,j,0), restart, report(4,9), mergePr, graceElapsed,
      nondet payload = targets(j).powerset().oneOf()
      nondet saved = Bool.oneOf()
      nondet staleItems = payload.powerset().oneOf()
      response(j,payload,staleItems,saved,v)
    }
  }
  action step = advance(Correct)
  val safe = and {
    not(audit.released) implies (t.phase == Assigned and t.worker == 4 and t.epoch == 9),
    t.links == audit.original, not(t.stopped), not(t.excluded),
    audit.retired.subseteq(Set(audit.by)),
    inbox.seen.exclude(inbox.pending).forall(j => targets(j).forall(i => facts.get(i).stamp >= generation(j))),
    issues.forall(i => facts.get(i).stamp == audit.high.get(i)),
    issues.forall(i => facts.get(i).stamp == 0 or
      jobs.exists(j => targets(j).contains(i) and generation(j) == facts.get(i).stamp and
                       facts.get(i).closed == closed(j,i)))
  }
}

module replay_mutants {
  import observation.* from "./observation"
  run sweepMixedTest = setup(Set(a,b),Assigned).then(receive(FirstB)).then(fetch(FirstB))
    .then(receive(Mixed)).then(fetch(Mixed)).then(response(Mixed,Set(a,b),Set(),true,Sweep))
    .expect(not(safe) and facts.get(a).closed and not(facts.get(b).closed) and inbox.pending == Set())
  run overwriteReopenTest = setup(Set(a,b),Assigned).then(receive(BaselineB)).then(fetch(BaselineB))
    .then(response(BaselineB,Set(b),Set(),true,Correct)).then(receive(FirstB)).then(fetch(FirstB))
    .then(receive(Mixed)).then(fetch(Mixed)).then(response(Mixed,Set(a,b),Set(),true,Correct))
    .expect(not(facts.get(b).closed) and inbox.pending == Set(FirstB))
    .then(response(FirstB,Set(b),Set(),true,Stale))
    .expect(not(safe) and facts.get(b).closed and facts.get(b).stamp == 2)
}

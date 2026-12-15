//! RR46-002：停止で駆動を打ち切っても、実行済みの配送の結果は核へ通して確定する。

use std::cell::Cell;
use std::rc::Rc;

use worksteal_domain::TimestampSecs;
use worksteal_runtime::{
  DispatchId, OrcaPort, OrcaStatusPort, OrcaStatusSample, PortBundle, PortError, PortErrorKind, RepoId, RuntimeInput,
  StartGateVerdict, SyncDriver, TimerInput, WorkerLaunch,
};

use crate::support::{RepoSpec, World, env};

const ALPHA: &str = "acme/alpha";

/// `start_worker` を呼んだ回数を外から読めるようにする。
struct CountingOrca<'a> {
  inner: &'a mut dyn OrcaPort,
  started: Rc<Cell<usize>>,
}

impl OrcaPort for CountingOrca<'_> {
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict {
    self.inner.check_start_gate(repo)
  }

  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError> {
    self.inner.record_start(repo)
  }

  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError> {
    self.started.set(self.started.get() + 1);
    self.inner.start_worker(launch)
  }

  fn lookup_worker(
    &mut self,
    key: &worksteal_runtime::IdempotencyKey,
    run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<worksteal_runtime::WorkerLookup, PortError> {
    self.inner.lookup_worker(key, run, stop)
  }
  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError> {
    self.inner.stop_worker(dispatch)
  }
}

impl OrcaStatusPort for CountingOrca<'_> {
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError> {
    self.inner.worker_status(dispatch)
  }
}

/// 起動命令 2 件のうち 1 件目の起動中に停止を受けると、1 件目の dispatch は核に記録されて行は完了し、
/// 2 件目は試行を予約せず、再起動後の配送で初めて起動する。
#[test]
fn rr46_002_a_stop_during_the_first_launch_still_records_its_dispatch() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  world.enqueue(ALPHA, &[5]);
  world.enqueue(ALPHA, &[6]);
  let started = Rc::new(Cell::new(0));
  let driver = SyncDriver::new(world.config_path(), env());
  let report = {
    let mut orca = CountingOrca { inner: &mut world.orca, started: Rc::clone(&started) };
    let mut ports = PortBundle {
      github: &mut world.github,
      orca: &mut orca,
      git: &mut world.git,
      host: &mut world.host,
      notifier: &mut world.notifier,
    };
    let core = world.core.as_mut().expect("core");
    let clock = worksteal_runtime::FakeClock::new(TimestampSecs::new(world.now));
    let input = RuntimeInput::Timer(TimerInput::ScheduleRound);
    driver.drive_until(core, &mut ports, &clock, input, &mut || started.get() > 0)
  };
  assert!(report.fatal.is_none(), "{:?}", report.fatal);
  assert!(report.interrupted, "the second launch is cut by the stop");
  assert_eq!(started.get(), 1, "only the first launch reached start_worker");
  assert_eq!(world.orca.distinct_starts(), 1);
  let recorded = world.core().view().dispatches().filter(|record| record.dispatch.is_some()).count();
  assert_eq!(recorded, 1, "the delivered launch is recorded in the core");
  let launches: Vec<_> = world.outbox().into_iter().filter(|row| row.1 == "SpawnWorker").collect();
  assert_eq!(launches.len(), 2, "{launches:?}");
  assert_eq!((launches[0].2.as_str(), launches[0].3), ("delivered", 1));
  assert_eq!((launches[1].2.as_str(), launches[1].3), ("pending", 0));
  world.boot();
  assert_eq!(world.orca.distinct_starts(), 2);
  let completed: Vec<_> =
    world.outbox().into_iter().filter(|row| row.1 == "SpawnWorker").map(|row| (row.2, row.3)).collect();
  assert_eq!(completed, [("delivered".into(), 1), ("delivered".into(), 1)]);
}

/// RRR46-002：停止を受けた後の最終確定（実行済みの配送の結果を核へ通す段）では、結果から生まれた行（ここでは
/// 起動の失敗を担当 Orca Bot へ知らせる行）を `InFlight` にしない。実行されない配送で試行を空費せず、`pending`・
/// 試行 0 のまま残して再起動の復旧に任せる。
#[test]
fn rrr46_002_the_final_settlement_after_a_stop_does_not_spend_attempts() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[7]);
  world.orca.fail_next_start(PortError::new(PortErrorKind::Rejected, "refused"));
  let started = Rc::new(Cell::new(0));
  let driver = SyncDriver::new(world.config_path(), env());
  let report = {
    let mut orca = CountingOrca { inner: &mut world.orca, started: Rc::clone(&started) };
    let mut ports = PortBundle {
      github: &mut world.github,
      orca: &mut orca,
      git: &mut world.git,
      host: &mut world.host,
      notifier: &mut world.notifier,
    };
    let core = world.core.as_mut().expect("core");
    let clock = worksteal_runtime::FakeClock::new(TimestampSecs::new(world.now));
    let input = RuntimeInput::Timer(TimerInput::ScheduleRound);
    driver.drive_until(core, &mut ports, &clock, input, &mut || started.get() > 0)
  };
  assert!(report.fatal.is_none(), "{:?}", report.fatal);
  assert_eq!(started.get(), 1);
  let rows = world.outbox();
  let launch: Vec<_> = rows.iter().filter(|row| row.1 == "SpawnWorker").collect();
  assert_eq!(launch.iter().map(|row| row.2.as_str()).collect::<Vec<_>>(), vec!["dead_letter"], "{rows:?}");
  let notices: Vec<_> = rows.iter().filter(|row| row.1 == "NotifyLieutenant").collect();
  assert_eq!(notices.len(), 1, "the abandoned launch is reported: {rows:?}");
  assert_eq!((notices[0].2.as_str(), notices[0].3), ("pending", 0), "the notice keeps all its attempts: {rows:?}");
}

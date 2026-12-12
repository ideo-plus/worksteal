//! SC-018：引き継げない未 push 差分の通知に、元の作業ツリーのパスを生成時の宛先・経路の Orca メール本文だけで載せる。

use worksteal_domain::{EscalationReason, OrcaWorkerStatus, TaskState, TimestampSecs, WorktreeState};
use worksteal_runtime::{
  ControlInput, HeartbeatInput, LieutenantMessage, LieutenantNotice, LieutenantNotifier, OrcaStatusSample, PoolControl,
  RuntimeInput, TimerInput, WorktreeActivity, WorktreeInspection, WorktreePath,
};

use crate::support::{RepoSpec, World, repo};

const ALPHA: &str = "acme/alpha";

/// 1 回割り当てて旧担当を終了させ、`child-1` に引き継げない未 push 差分を置いて再割当を待たせる。
fn unsafe_prior() -> (World, worksteal_runtime::TaskUlid, WorktreePath) {
  prior_under(None, false)
}

/// `root` を子作業ツリーの置き場にして旧担当を作る（`None` は一時ディレクトリの `worktrees`）。
fn prior_under(root: Option<WorktreePath>, safe: bool) -> (World, worksteal_runtime::TaskUlid, WorktreePath) {
  prior_with(&[RepoSpec::new(ALPHA, 1)], "", root, Some(safe))
}

/// 設定に `extra`（`lieutenant_bot` の直後の行）を足して旧担当を作る。`inspection` が `None` なら検査結果を置かない
/// （偽の Git が検査に失敗する）。
fn prior_with(
  repos: &[RepoSpec],
  extra: &str,
  root: Option<WorktreePath>,
  inspection: Option<bool>,
) -> (World, worksteal_runtime::TaskUlid, WorktreePath) {
  let mut world = World::start(repos, false);
  if !extra.is_empty() {
    let yaml = crate::support::config_yaml(&world.db_path(), repos, false).replacen(
      "    lieutenant_bot: lieutenant\n",
      &format!("    lieutenant_bot: lieutenant\n{extra}"),
      1,
    );
    reload(&mut world, &yaml);
  }
  let root = root.unwrap_or_else(|| WorktreePath::parse(&world.dir.path().join("worktrees")).expect("root"));
  world.git = worksteal_runtime::FakeGitWorktree::new(root.clone());
  let task = world.enqueue(ALPHA, &[83]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch,
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  }));
  world.control(ControlInput::Pool(PoolControl::RecoverWorker { repo: repo(ALPHA), worker }));
  world.advance(3_600);
  world.timer(TimerInput::CooldownSweep);
  let prior = root.child("child-1").expect("path");
  if let Some(safe) = inspection {
    world.git.set_inspection(
      prior.clone(),
      WorktreeInspection {
        state: WorktreeState::NoPrWithUnpushedLocalDiff,
        unpushed_safe: safe,
        inspected_at: TimestampSecs::new(world.now),
        pushed_branch: None,
      },
    );
  }
  (world, task, prior)
}

fn unsafe_notices(world: &World) -> Vec<LieutenantMessage> {
  world
    .notifier
    .delivered()
    .iter()
    .filter(|m| matches!(m.body, LieutenantNotice::Escalated { reason: EscalationReason::UnpushedDiffUnsafe, .. }))
    .cloned()
    .collect()
}

#[test]
fn sc_018_orca_mail_body_names_the_prior_worktree() {
  let (mut world, task, prior) = unsafe_prior();
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  let notices = unsafe_notices(&world);
  let [notice] = notices.as_slice() else { panic!("one escalation: {notices:?}") };
  let body = LieutenantNotifier::render_body(notice);
  let expected = format!("worktree_path: {}\n", serde_json::to_string(&prior.to_stored()).expect("json"));
  assert!(body.contains(&expected), "the body names the prior worktree: {body}");
}

fn config_with(world: &World, escalation: Option<&str>, repos: &[RepoSpec]) -> String {
  let yaml = crate::support::config_yaml(&world.db_path(), repos, false);
  match escalation {
    | Some(section) => yaml.replacen(
      "    lieutenant_bot: lieutenant\n",
      &format!("    lieutenant_bot: lieutenant\n    escalation:\n{section}"),
      1,
    ),
    | None => yaml,
  }
}

fn reload(world: &mut World, yaml: &str) {
  world.rewrite_config(yaml);
  let report = world.drive(RuntimeInput::Config(worksteal_runtime::ConfigInput::ReloadRequested));
  assert!(report.fatal.is_none(), "{report:?}");
  assert!(
    report.replies.iter().all(|r| !matches!(r, worksteal_runtime::ControlReply::ReloadRejected(_))),
    "{:?}",
    report.replies
  );
}

/// 初回の配送に失敗した後で宛先・経路・登録が変わったら、パス付きの通知を送らずに残し、戻れば 1 回だけ送る。
fn held_until_restored(changed: &str, escalation: Option<&str>, repos: &[RepoSpec]) {
  let (mut world, _task, _prior) = unsafe_prior();
  world.notifier.fail_next(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "down"));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.outbox_status("notify:"), vec!["failed_retry".to_string()], "{changed}");
  let original = config_with(&world, None, &[RepoSpec::new(ALPHA, 1)]);
  let changed_yaml = config_with(&world, escalation, repos);
  reload(&mut world, &changed_yaml);
  for _ in 0..12 {
    world.advance(3_600);
    world.timer(TimerInput::ScheduleRound);
  }
  assert!(unsafe_notices(&world).is_empty(), "{changed}: nothing is sent while the route differs");
  assert_eq!(world.outbox_status("notify:"), vec!["failed_retry".to_string()], "{changed}");
  reload(&mut world, &original);
  world.advance(3_600);
  world.timer(TimerInput::ScheduleRound);
  let sent = unsafe_notices(&world);
  let [notice] = sent.as_slice() else { panic!("{changed}: sent once after the restore: {sent:?}") };
  assert_eq!(notice.target_bot, "lieutenant", "{changed}");
  assert_eq!(world.outbox_status("notify:"), vec!["delivered".to_string()], "{changed}");
}

#[test]
fn sc_018_a_changed_target_bot_holds_the_path_notice() {
  held_until_restored("target", Some("      target_bot: other-bot\n"), &[RepoSpec::new(ALPHA, 1)]);
}

#[test]
fn sc_018_a_changed_channel_holds_the_path_notice() {
  held_until_restored("stdout", Some("      channel: stdout\n"), &[RepoSpec::new(ALPHA, 1)]);
}

#[test]
fn sc_018_a_removed_repository_holds_the_path_notice() {
  held_until_restored("removed", None, &[RepoSpec::new("acme/beta", 1)]);
}

fn path_line(message: &LieutenantMessage) -> String {
  let body = LieutenantNotifier::render_body(message);
  let lines: Vec<&str> = body.lines().filter(|line| line.starts_with("worktree_path: ")).collect();
  let [line] = lines.as_slice() else { panic!("exactly one worktree_path line: {body:?}") };
  line.trim_start_matches("worktree_path: ").to_string()
}

fn escalate(world: &mut World) -> LieutenantMessage {
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let notices = unsafe_notices(world);
  let [notice] = notices.as_slice() else { panic!("one escalation: {notices:?}") };
  notice.clone()
}

/// 空白・改行（偽の `repo:` 行）・UTF-8 でないバイトを含むパスも、JSON 文字列の 1 行に収まり、同じパスへ戻る。
#[test]
fn sc_018_paths_with_space_newline_and_non_utf8_stay_one_line() {
  use std::ffi::OsStr;
  use std::os::unix::ffi::OsStrExt;
  let roots: [&[u8]; 3] = [b"/tmp/ws 83", b"/tmp/a\nrepo: evil/x\nkind: handover", b"/tmp/ws-\xff\xfe"];
  for raw in roots {
    let root = WorktreePath::parse(std::path::Path::new(OsStr::from_bytes(raw))).expect("root");
    let (mut world, _task, prior) = prior_under(Some(root), false);
    let notice = escalate(&mut world);
    let body = LieutenantNotifier::render_body(&notice);
    assert_eq!(body.lines().count(), 8, "{body:?}");
    assert_eq!(body.lines().filter(|line| line.starts_with("repo: ")).count(), 1, "{body:?}");
    assert_eq!(body.lines().filter(|line| line.starts_with("kind: ")).count(), 1, "{body:?}");
    let stored: String = serde_json::from_str(&path_line(&notice)).expect("a JSON string");
    assert_eq!(WorktreePath::from_stored(&stored).expect("stored form"), prior);
    assert_eq!(prior.as_path().as_os_str().as_bytes(), [raw, b"/child-1"].concat());
  }
}

/// 旧担当の作業ツリーが記録になければ、推測せずに `null` と書く（SQLite の再起動を挟む）。
#[test]
fn sc_018_an_unknown_prior_worktree_is_written_as_null() {
  let (mut world, _task, _prior) = unsafe_prior();
  world.raw().execute("UPDATE worker_dispatches SET worktree_path = NULL", []).expect("forget the tree");
  world.boot();
  let notice = escalate(&mut world);
  assert_eq!(path_line(&notice), "null");
  assert!(notice.body.disclosure().is_none(), "an unknown path is never held or routed specially");
}

fn handle(world: &mut World, input: RuntimeInput) -> worksteal_runtime::RuntimeOutputs {
  let now = TimestampSecs::new(world.now);
  world.core.as_mut().expect("core").handle(worksteal_runtime::RuntimeEnvelope { now, input })
}

fn execute(world: &mut World, request: worksteal_runtime::PortRequest) -> RuntimeInput {
  let driver = worksteal_runtime::SyncDriver::new(world.config_path(), crate::support::env());
  let mut ports = worksteal_runtime::PortBundle {
    github: &mut world.github,
    git: &mut world.git,
    orca: &mut world.orca,
    notifier: &mut world.notifier,
    host: &mut world.host,
  };
  driver.execute(&mut ports, request)
}

/// 起動配送時の再検査で拒否されたら、起動命令の元の作業ツリーを載せる（新しい担当の空の予約行からは引かない）。
#[test]
fn sc_018_a_launch_time_rejection_names_the_tree_of_the_launch_order() {
  let (mut world, task, prior) = prior_under(None, true);
  let mut checked_reservation = false;
  for _ in 0..4 {
    let mut queue: std::collections::VecDeque<_> =
      handle(&mut world, RuntimeInput::Timer(TimerInput::ScheduleRound)).requests.into();
    while let Some(request) = queue.pop_front() {
      if matches!(
        &request,
        worksteal_runtime::PortRequest::Deliver { payload, .. }
          if matches!(payload.as_ref(), worksteal_runtime::OutboxPayload::Launch(_))
      ) {
        let owner = world.core().view().dispatches().find(|d| d.task == task).cloned().expect("owner");
        assert_eq!(owner.worktree, None, "the new owner's reservation replaced the prior record");
        checked_reservation = true;
        world.git.set_inspection(
          prior.clone(),
          WorktreeInspection {
            state: WorktreeState::NoPrWithUnpushedLocalDiff,
            unpushed_safe: false,
            inspected_at: TimestampSecs::new(world.now),
            pushed_branch: None,
          },
        );
      }
      let input = execute(&mut world, request);
      queue.extend(handle(&mut world, input).requests);
    }
  }
  assert!(checked_reservation, "the handover launch was delivered");
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  assert_eq!(world.orca.distinct_starts(), 1, "only the first owner was ever started");
  let notices = unsafe_notices(&world);
  let [notice] = notices.as_slice() else { panic!("one escalation: {notices:?}") };
  let stored: String = serde_json::from_str(&path_line(notice)).expect("json");
  assert_eq!(stored, prior.to_stored());
}

/// 送信に失敗したまま SQLite ごと再起動しても、同じキー・同じ宛先・同じパスで 1 回だけ届く。
#[test]
fn sc_018_a_restart_resends_the_same_key_target_and_path() {
  let (mut world, _task, prior) = unsafe_prior();
  world.notifier.fail_next(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "down"));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let rows: Vec<_> = world.outbox().into_iter().filter(|(k, ..)| k.starts_with("notify:")).collect();
  let [(key, ..)] = rows.as_slice() else { panic!("one notice row: {rows:?}") };
  let key = key.clone();
  world.boot();
  world.advance(3_600);
  world.timer(TimerInput::ScheduleRound);
  let sent = unsafe_notices(&world);
  let [notice] = sent.as_slice() else { panic!("{sent:?}") };
  assert_eq!((notice.idempotency_key.as_str(), notice.target_bot.as_str()), (key.as_str(), "lieutenant"));
  assert_eq!(notice.body.disclosure().map(|d| &d.path), Some(&prior));
}

/// 保留中に再起動しても保留が続き、試行回数は変わらない。設定を戻した再起動の後に 1 回だけ届く。
#[test]
fn sc_018_a_held_notice_survives_restarts_without_spending_attempts() {
  let (mut world, _task, _prior) = unsafe_prior();
  world.notifier.fail_next(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "down"));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let spent = |world: &World| world.outbox().into_iter().find(|(k, ..)| k.starts_with("notify:")).expect("row").3;
  let before = spent(&world);
  let original = config_with(&world, None, &[RepoSpec::new(ALPHA, 1)]);
  world.rewrite_config(&config_with(&world, Some("      target_bot: other-bot\n"), &[RepoSpec::new(ALPHA, 1)]));
  world.boot();
  for _ in 0..3 {
    world.advance(3_600);
    world.timer(TimerInput::ScheduleRound);
  }
  assert!(unsafe_notices(&world).is_empty());
  assert_eq!(spent(&world), before, "a held notice spends no attempts");
  world.rewrite_config(&original);
  world.boot();
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(unsafe_notices(&world).len(), 1);
}

/// 削除して同じ名前で登録し直しても、宛先が違えば保留し、生成時と同じ宛先・経路で登録し直せば届く。
#[test]
fn sc_018_a_reregistered_repository_must_match_the_fixed_route() {
  let (mut world, _task, _prior) = unsafe_prior();
  world.notifier.fail_next(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "down"));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let original = config_with(&world, None, &[RepoSpec::new(ALPHA, 1)]);
  let yaml = config_with(&world, None, &[RepoSpec::new("acme/beta", 1)]);
  reload(&mut world, &yaml);
  let yaml = config_with(&world, Some("      target_bot: other-bot\n"), &[RepoSpec::new(ALPHA, 1)]);
  reload(&mut world, &yaml);
  world.advance(3_600);
  world.timer(TimerInput::ScheduleRound);
  assert!(unsafe_notices(&world).is_empty(), "same name, different target");
  let yaml = config_with(&world, None, &[RepoSpec::new("acme/beta", 1)]);
  reload(&mut world, &yaml);
  reload(&mut world, &original);
  world.advance(3_600);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(unsafe_notices(&world).len(), 1, "same name, same target and channel");
}

/// 一時エラーは従来のバックオフで試行を消費するが、上限に達しても `dead_letter` にせず、試行を戻して保留する。
/// 配送断念の通知も連鎖させない（パスを他へ出さない）。上限を越えて失敗が続いても、受理されれば 1 回だけ届く。
#[test]
fn sc_018_unavailable_respects_backoff_and_holds_at_the_limit() {
  use worksteal_runtime::PortErrorKind::Unavailable;
  let (mut world, _task, prior) = unsafe_prior();
  for _ in 0..14 {
    world.notifier.fail_next(port_error(Unavailable));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!((world.notifier.attempts(), notice_row(&world)), (1, ("failed_retry".to_string(), 1)));
  world.advance(4);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.notifier.attempts(), 1, "the 5 second backoff is respected");
  world.advance(1);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!((world.notifier.attempts(), notice_row(&world)), (2, ("failed_retry".to_string(), 2)));
  for sent in 3..=14 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
    assert_eq!(world.notifier.attempts(), sent);
    let spent = i64::try_from(sent.min(9)).expect("small");
    assert_eq!(notice_row(&world), ("failed_retry".to_string(), spent), "failure {sent}");
  }
  world.advance(299);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.notifier.attempts(), 14, "a held notice waits 300 seconds");
  world.advance(1);
  world.timer(TimerInput::ScheduleRound);
  for _ in 0..3 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  assert_eq!(world.notifier.attempts(), 15, "nothing is sent after the success");
  let sent = unsafe_notices(&world);
  let [notice] = sent.as_slice() else { panic!("delivered once: {sent:?}") };
  assert_eq!(notice.target_bot, "lieutenant");
  assert_eq!(notice.body.disclosure().map(|d| &d.path), Some(&prior));
  assert_eq!(notice_row(&world).0, "delivered");
  assert!(world.outbox().iter().all(|(key, ..)| !key.starts_with("dead-letter:")), "{:?}", world.outbox());
}

/// 送った後、配送の記録を保存する前に核が落ちても、再起動で同じキー・同じパスを再送する（送達済みと決めつけない）。
#[test]
fn sc_018_a_crash_after_sending_resends_after_restart() {
  let (mut world, _task, prior) = unsafe_prior();
  'rounds: for _ in 0..3 {
    let mut queue: std::collections::VecDeque<_> =
      handle(&mut world, RuntimeInput::Timer(TimerInput::ScheduleRound)).requests.into();
    while let Some(request) = queue.pop_front() {
      let is_notice = matches!(
        &request,
        worksteal_runtime::PortRequest::Deliver { payload, .. }
          if matches!(payload.as_ref(), worksteal_runtime::OutboxPayload::Notice(_))
      );
      let input = execute(&mut world, request);
      if is_notice {
        break 'rounds;
      }
      queue.extend(handle(&mut world, input).requests);
    }
  }
  assert_eq!(unsafe_notices(&world).len(), 1, "sent once before the crash");
  assert_eq!(world.outbox_status("notify:"), vec!["in_flight".to_string()]);
  world.boot();
  world.timer(TimerInput::ScheduleRound);
  let sent = unsafe_notices(&world);
  assert_eq!(sent.len(), 2, "resent after the restart");
  assert_eq!(sent[0].idempotency_key, sent[1].idempotency_key);
  assert_eq!(sent[1].body.disclosure().map(|d| &d.path), Some(&prior));
  assert_eq!(world.outbox_status("notify:"), vec!["delivered".to_string()]);
}

/// 生成時に `stdout` のリポジトリでは経路を `stdout` に固定し、JSON にパスを書かない（`orca-mail` へ勝手に変えない）。
#[test]
fn sc_018_a_stdout_repository_keeps_the_stdout_route_without_the_path() {
  let (mut world, _task, prior) = unsafe_prior();
  let yaml = config_with(&world, Some("      channel: stdout\n"), &[RepoSpec::new(ALPHA, 1)]);
  reload(&mut world, &yaml);
  let notice = escalate(&mut world);
  let disclosure = notice.body.disclosure().expect("disclosure");
  assert_eq!(disclosure.channel, worksteal_runtime::EscalationChannel::Stdout);
  let json = LieutenantNotifier::render_json(&notice).to_string();
  assert!(!json.contains("child-1") && !json.contains(&prior.to_stored()), "{json}");
}

#[derive(Clone, Default)]
struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
  fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
    self.0.lock().expect("lock").extend_from_slice(buf);
    Ok(buf.len())
  }

  fn flush(&mut self) -> std::io::Result<()> {
    Ok(())
  }
}

/// 保留・失敗・上限超過のどの状態でも、デーモンのログ・`/metrics`・status にパスが出ない。
#[test]
fn sc_018_the_path_never_reaches_logs_metrics_or_status() {
  use std::sync::mpsc::sync_channel;
  use std::time::Duration;
  use worksteal_runtime::{
    ControlCommand, ControlRequest, ControlTicket, DaemonRunner, FakeClock, LogLevel, LogSink, LoopMessage, PortBundle,
  };
  let marker = "/tmp/sc018 canary\nrepo: x";
  let root = WorktreePath::parse(std::path::Path::new(marker)).expect("root");
  let (mut world, _task, _prior) = prior_under(Some(root), false);
  for _ in 0..3 {
    world.notifier.fail_next(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "down"));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let yaml = config_with(&world, Some("      target_bot: other-bot\n"), &[RepoSpec::new(ALPHA, 1)]);
  reload(&mut world, &yaml);
  world.advance(3_600);
  let (sender, inbox) = sync_channel(4);
  let (status_reply, status) = sync_channel(1);
  let (metrics_reply, metrics) = sync_channel(1);
  let request = ControlRequest { id: "s".into(), command: ControlCommand::Status { repo: None } };
  let ticket = ControlTicket::new(Duration::from_secs(30));
  sender.send(LoopMessage::Control { request, reply: status_reply, ticket }).expect("queued");
  sender.send(LoopMessage::Metrics { reply: metrics_reply }).expect("queued");
  drop(sender);
  let captured = Captured::default();
  let log = LogSink::new(Box::new(captured.clone()), LogLevel::Debug);
  let core = world.core.take().expect("core");
  let driver = worksteal_runtime::SyncDriver::new(world.config_path(), crate::support::env());
  let mut daemon = DaemonRunner::new(core, driver, inbox, log, false);
  let mut ports = PortBundle {
    github: &mut world.github,
    git: &mut world.git,
    orca: &mut world.orca,
    notifier: &mut world.notifier,
    host: &mut world.host,
  };
  daemon.run(Some(&mut ports), &FakeClock::new(TimestampSecs::new(world.now)));
  let status = format!("{:?}", status.recv_timeout(Duration::from_secs(30)).expect("status"));
  let metrics = metrics.recv_timeout(Duration::from_secs(30)).expect("metrics");
  let log = String::from_utf8_lossy(&captured.0.lock().expect("lock")).to_string();
  assert!(!log.is_empty() && !metrics.is_empty());
  for (name, surface) in [("log", &log), ("metrics", &metrics), ("status", &status)] {
    for needle in ["sc018 canary", "sc018\\u0020canary", "child-1"] {
      assert!(!surface.contains(needle), "{name} leaks {needle:?}: {surface}");
    }
  }
  assert!(unsafe_notices(&world).is_empty(), "held while the target differs");
}

fn port_error(kind: worksteal_runtime::PortErrorKind) -> worksteal_runtime::PortError {
  worksteal_runtime::PortError::new(kind, "scripted")
}

/// `notify:` の行の `(status, attempt)`。
fn notice_row(world: &World) -> (String, i64) {
  let rows: Vec<_> = world.outbox().into_iter().filter(|(key, ..)| key.starts_with("notify:")).collect();
  let [(_, _, status, attempt)] = rows.as_slice() else { panic!("one notice row: {rows:?}") };
  (status.clone(), *attempt)
}

fn try_reload(world: &mut World, yaml: &str) -> bool {
  world.rewrite_config(yaml);
  let report = world.drive(RuntimeInput::Config(worksteal_runtime::ConfigInput::ReloadRequested));
  assert!(report.fatal.is_none(), "{report:?}");
  !report.replies.iter().any(|r| matches!(r, worksteal_runtime::ControlReply::ReloadRejected(_)))
}

/// 送信側が宛先にできない名前は、設定の段階で拒否する（`lieutenant_bot` を既定にした場合も同じ）。
#[test]
fn sc_018_config_rejects_target_bots_the_sender_cannot_address() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let long = "a".repeat(65);
  let invalid = ["\"worksteal 中将\"", "\"-bot\"", "\"tab\\tbot\"", long.as_str()];
  for name in invalid {
    let yaml = config_with(&world, Some(&format!("      target_bot: {name}\n")), &[RepoSpec::new(ALPHA, 1)]);
    assert!(!try_reload(&mut world, &yaml), "target_bot {name} is rejected");
    let yaml = config_with(&world, None, &[RepoSpec::new(ALPHA, 1)]).replacen(
      "    lieutenant_bot: lieutenant\n",
      &format!("    lieutenant_bot: {name}\n"),
      1,
    );
    assert!(!try_reload(&mut world, &yaml), "the default from lieutenant_bot {name} is rejected");
  }
  let valid = config_with(&world, Some("      target_bot: \"worksteal中将\"\n"), &[RepoSpec::new(ALPHA, 1)]);
  assert!(try_reload(&mut world, &valid));
  assert_eq!(world.core().view().config().repositories()[0].escalation.target_bot, "worksteal中将");
}

/// 宛先不明を否定できない `Rejected`（偽の Orca の `ok:false` を含む）は、試行を消費せず間隔を空けて保留し、
/// 上限の回数を超えても打ち切らない。宛先が受け付けた時点で 1 回だけ届く。
#[test]
fn sc_018_a_rejected_send_holds_without_spending_attempts() {
  use worksteal_runtime::PortErrorKind::Rejected;
  let (mut world, _task, prior) = unsafe_prior();
  for _ in 0..12 {
    world.notifier.fail_next(port_error(Rejected));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.notifier.attempts(), 1);
  assert_eq!(notice_row(&world), ("failed_retry".to_string(), 0), "held without spending an attempt");
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.notifier.attempts(), 1, "no immediate retry");
  for round in 2..=12 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
    assert_eq!(world.notifier.attempts(), round);
    assert_eq!(notice_row(&world), ("failed_retry".to_string(), 0), "round {round}");
  }
  assert!(unsafe_notices(&world).is_empty());
  world.advance(300);
  world.timer(TimerInput::ScheduleRound);
  for _ in 0..3 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  let sent = unsafe_notices(&world);
  let [notice] = sent.as_slice() else { panic!("delivered once: {sent:?}") };
  assert_eq!(notice.target_bot, "lieutenant");
  assert_eq!(notice.body.disclosure().map(|d| &d.path), Some(&prior));
  assert_eq!(notice_row(&world).0, "delivered");
}

/// `Rejected` で保留した通知は、再起動・設定の変更と復旧・別のリポジトリの配送の進行を経ても試行を消費せず、
/// 同じ有効な宛先が受け付けたときに 1 回だけ届く。
#[test]
fn sc_018_a_rejected_hold_survives_restarts_reloads_and_other_deliveries() {
  use worksteal_runtime::PortErrorKind::Rejected;
  const BETA: &str = "acme/beta";
  let repos = [RepoSpec::new(ALPHA, 1), RepoSpec::new(BETA, 1)];
  let (mut world, _task, _prior) = prior_with(&repos, "", None, Some(false));
  for _ in 0..3 {
    world.notifier.fail_next(port_error(Rejected));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  world.boot();
  world.advance(300);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!((world.notifier.attempts(), notice_row(&world)), (2, ("failed_retry".to_string(), 0)));
  let original = crate::support::config_yaml(&world.db_path(), &repos, false);
  let changed = original.replacen(
    "    lieutenant_bot: lieutenant\n",
    "    lieutenant_bot: lieutenant\n    escalation:\n      target_bot: other-bot\n",
    1,
  );
  reload(&mut world, &changed);
  let starts = world.orca.distinct_starts();
  let beta = world.enqueue(BETA, &[90]);
  for _ in 0..3 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  assert_eq!(world.state(BETA, &beta), TaskState::Assigned, "other deliveries progress");
  assert_eq!(world.orca.distinct_starts(), starts + 1);
  assert_eq!(world.notifier.attempts(), 2, "nothing is sent while the target differs");
  reload(&mut world, &original);
  assert_eq!((world.notifier.attempts(), notice_row(&world)), (3, ("failed_retry".to_string(), 0)), "rejected again");
  world.advance(300);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(unsafe_notices(&world).len(), 1);
  assert_eq!(notice_row(&world).0, "delivered");
}

/// 保存済みの宛先が送信できない名前なら、送らず・補正せず・試行を消費せずに保留し続ける。
#[test]
fn sc_018_a_stored_invalid_target_is_held_and_never_corrected() {
  let (mut world, _task, _prior) = unsafe_prior();
  world.notifier.fail_next(port_error(worksteal_runtime::PortErrorKind::Unavailable));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(notice_row(&world), ("failed_retry".to_string(), 1));
  world
    .raw()
    .execute(
      "UPDATE outbox_entries SET payload_json = json_set(payload_json, '$.target_bot', 'worksteal 中将') \
       WHERE idempotency_key LIKE 'notify:%'",
      [],
    )
    .expect("store an invalid target");
  world.boot();
  let invalid = config_with(&world, Some("      target_bot: \"worksteal 中将\"\n"), &[RepoSpec::new(ALPHA, 1)]);
  assert!(!try_reload(&mut world, &invalid), "the invalid name cannot become the current target");
  for _ in 0..12 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  assert!(unsafe_notices(&world).is_empty(), "never sent to the invalid name");
  assert_eq!(notice_row(&world), ("failed_retry".to_string(), 1));
  let original = config_with(&world, None, &[RepoSpec::new(ALPHA, 1)]);
  reload(&mut world, &original);
  for _ in 0..3 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  assert!(unsafe_notices(&world).is_empty(), "the invalid name is not corrected to another bot");
  assert_eq!(notice_row(&world), ("failed_retry".to_string(), 1));
}

/// 開示を持たない通知（パス不明）の `Rejected` と、開示付き通知の一時エラーは、従来どおり扱う。
#[test]
fn sc_018_unrelated_rejections_and_transient_errors_keep_their_behavior() {
  let (mut world, _task, _prior) = unsafe_prior();
  world.raw().execute("UPDATE worker_dispatches SET worktree_path = NULL", []).expect("forget the tree");
  world.boot();
  world.notifier.fail_next(port_error(worksteal_runtime::PortErrorKind::Rejected));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(notice_row(&world), ("dead_letter".to_string(), 1), "a notice without a path is abandoned as before");

  let (mut world, _task, _prior) = unsafe_prior();
  world.notifier.fail_next(port_error(worksteal_runtime::PortErrorKind::Unavailable));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(notice_row(&world), ("failed_retry".to_string(), 1), "a transient error spends an attempt");
}

fn escalated_line(world: &mut World) -> String {
  for _ in 0..3 {
    world.timer(TimerInput::ScheduleRound);
  }
  let notices = unsafe_notices(world);
  let [notice] = notices.as_slice() else { panic!("one escalation: {notices:?}") };
  path_line(notice)
}

/// 検査そのものが失敗しても、旧担当の作業ツリーを載せる。
#[test]
fn sc_018_an_inspection_failure_names_the_prior_tree() {
  let (mut world, task, prior) = prior_with(&[RepoSpec::new(ALPHA, 1)], "", None, None);
  let line = escalated_line(&mut world);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  assert_eq!(line, serde_json::to_string(&prior.to_stored()).expect("json"));
}

/// `escalate_only` では、安全な検査結果でも昇格し、旧担当の作業ツリーを載せる。
#[test]
fn sc_018_escalate_only_names_the_prior_tree() {
  let extra = "    worktree:\n      unpushed_diff_policy: escalate_only\n";
  let (mut world, task, prior) = prior_with(&[RepoSpec::new(ALPHA, 1)], extra, None, Some(true));
  let line = escalated_line(&mut world);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  assert_eq!(line, serde_json::to_string(&prior.to_stored()).expect("json"));
}

/// 昇格の前からログを捕まえ、昇格・一時エラー・`Rejected` の保留・宛先変更の保留のどの時点でもパスを書かない。
#[test]
fn sc_018_logs_from_before_escalation_through_failures_never_carry_the_path() {
  use std::sync::mpsc::sync_channel;
  use std::time::Duration;
  use worksteal_runtime::PortErrorKind::{Malformed, Rejected, Unavailable};
  use worksteal_runtime::{
    ControlCommand, ControlRequest, ControlTicket, DaemonRunner, FakeClock, LogLevel, LogSink, LoopMessage, PortBundle,
  };
  let marker = "/tmp/sc018 canary\nrepo: x";
  let root = WorktreePath::parse(std::path::Path::new(marker)).expect("root");
  let (mut world, task, _prior) = prior_under(Some(root), false);
  world.notifier.fail_next(port_error(Unavailable));
  world.notifier.fail_next(port_error(Rejected));
  world.notifier.fail_next(port_error(Malformed));
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued, "the capture starts before the escalation");
  let fast = |yaml: String| yaml.replacen("daemon:\n", "daemon:\n  tick_interval_sec: 1\n", 1);
  world.rewrite_config(&fast(config_with(&world, None, &[RepoSpec::new(ALPHA, 1)])));
  world.boot();
  let dispatch = world.core().view().dispatches().find(|d| d.task == task).and_then(|d| d.dispatch.clone());
  world.orca.set_status(dispatch.expect("prior dispatch"), OrcaStatusSample::Known(OrcaWorkerStatus::Errored));
  let captured = Captured::default();
  let mut surfaces = Vec::new();
  let mut runs = 0;
  let mut retargeted = false;
  while !retargeted {
    if world.notifier.attempts() >= 3 {
      world.rewrite_config(&fast(config_with(
        &world,
        Some("      target_bot: other-bot\n"),
        &[RepoSpec::new(ALPHA, 1)],
      )));
      retargeted = true;
    }
    if runs > 0 {
      world.boot();
      world.advance(3_600);
    }
    runs += 1;
    assert!(runs <= 8, "the escalation and both failures happen within a few daemon runs");
    let (sender, inbox) = sync_channel(4);
    let (status_reply, status) = sync_channel(1);
    let (metrics_reply, metrics) = sync_channel(1);
    let request = ControlRequest { id: "s".into(), command: ControlCommand::Status { repo: None } };
    let ticket = ControlTicket::new(Duration::from_secs(30));
    sender.send(LoopMessage::Control { request, reply: status_reply, ticket }).expect("queued");
    sender.send(LoopMessage::Metrics { reply: metrics_reply }).expect("queued");
    let closer = std::thread::spawn(move || {
      std::thread::sleep(Duration::from_millis(2_500));
      drop(sender);
    });
    let log = LogSink::new(Box::new(captured.clone()), LogLevel::Debug);
    let core = world.core.take().expect("core");
    let driver = worksteal_runtime::SyncDriver::new(world.config_path(), crate::support::env());
    let mut daemon = DaemonRunner::new(core, driver, inbox, log, false);
    let mut ports = PortBundle {
      github: &mut world.github,
      git: &mut world.git,
      orca: &mut world.orca,
      notifier: &mut world.notifier,
      host: &mut world.host,
    };
    daemon.run(Some(&mut ports), &FakeClock::new(TimestampSecs::new(world.now)));
    closer.join().expect("closer");
    surfaces.push(format!("{:?}", status.recv_timeout(Duration::from_secs(30)).expect("status")));
    surfaces.push(metrics.recv_timeout(Duration::from_secs(30)).expect("metrics"));
  }
  world.boot();
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated, "escalated inside the captured runs");
  assert_eq!(
    world.notifier.attempts(),
    3,
    "a transient failure, a rejection and a malformed reply ran under the capture"
  );
  assert!(unsafe_notices(&world).is_empty());
  let log = String::from_utf8_lossy(&captured.0.lock().expect("lock")).to_string();
  let failures =
    log.lines().filter(|line| line.contains("\"event\":\"port_failed\"") && line.contains("\"port\":\"notifier\""));
  assert_eq!(failures.count(), 3, "every notifier failure was logged: {log}");
  surfaces.push(log);
  for surface in &surfaces {
    for needle in ["sc018 canary", "sc018\\u0020canary", "child-1"] {
      assert!(!surface.contains(needle), "leaks {needle:?}: {surface}");
    }
  }
}

/// 応答の形が壊れた失敗（`ok` を欠く `bot_not_found` など `Malformed`）も、宛先不明を否定できないので、
/// 試行を消費せず 300 秒ごとに保留し、受理されたら 1 回だけ届けて止まる。
#[test]
fn sc_018_a_malformed_send_holds_without_spending_attempts() {
  use worksteal_runtime::PortErrorKind::Malformed;
  let (mut world, _task, prior) = unsafe_prior();
  for _ in 0..12 {
    world.notifier.fail_next(port_error(Malformed));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!((world.notifier.attempts(), notice_row(&world)), (1, ("failed_retry".to_string(), 0)));
  world.advance(299);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.notifier.attempts(), 1, "no retry before 300 seconds");
  world.advance(1);
  world.timer(TimerInput::ScheduleRound);
  for round in 2..=12 {
    if round > 2 {
      world.advance(300);
      world.timer(TimerInput::ScheduleRound);
    }
    assert_eq!((world.notifier.attempts(), notice_row(&world)), (round, ("failed_retry".to_string(), 0)));
  }
  world.advance(300);
  world.timer(TimerInput::ScheduleRound);
  for _ in 0..3 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  assert_eq!(world.notifier.attempts(), 13, "nothing is sent after the success");
  let sent = unsafe_notices(&world);
  let [notice] = sent.as_slice() else { panic!("delivered once: {sent:?}") };
  assert_eq!(
    notice.body.disclosure().map(|d| (&d.path, d.channel)),
    Some((&prior, worksteal_runtime::EscalationChannel::OrcaMail))
  );
  assert_eq!(notice_row(&world).0, "delivered");
}

/// 失敗の種類が入れ替わり上限を越えて続いても、再起動・設定の変更と復旧・別の配送の進行を挟んで、打ち切らず・
/// 振り替えずに保留し、同じキー・宛先・経路で 1 回だけ届く。
#[test]
fn sc_018_alternating_failures_beyond_the_limit_never_abandon_the_path_notice() {
  use worksteal_runtime::PortErrorKind::{Malformed, Rejected, Unavailable};
  const BETA: &str = "acme/beta";
  let repos = [RepoSpec::new(ALPHA, 1), RepoSpec::new(BETA, 1)];
  let (mut world, _task, prior) = prior_with(&repos, "", None, Some(false));
  let kinds = [
    Unavailable,
    Malformed,
    Rejected,
    Unavailable,
    Unavailable,
    Malformed,
    Rejected,
    Unavailable,
    Unavailable,
    Unavailable,
    Unavailable,
    Unavailable,
    Unavailable,
    Unavailable,
    Malformed,
    Unavailable,
    Unavailable,
  ];
  for kind in kinds {
    world.notifier.fail_next(port_error(kind));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let rows: Vec<_> = world.outbox().into_iter().filter(|(k, ..)| k.starts_with("notify:")).collect();
  let key = rows[0].0.clone();
  let original = crate::support::config_yaml(&world.db_path(), &repos, false);
  let changed = original.replacen(
    "    lieutenant_bot: lieutenant\n",
    "    lieutenant_bot: lieutenant\n    escalation:\n      target_bot: other-bot\n",
    1,
  );
  let mut beta = None;
  while world.notifier.attempts() < kinds.len() {
    let sent = world.notifier.attempts();
    if sent == 4 {
      world.boot();
    }
    if sent == 7 && beta.is_none() {
      reload(&mut world, &changed);
      let starts = world.orca.distinct_starts();
      let task = world.enqueue(BETA, &[90]);
      for _ in 0..3 {
        world.advance(300);
        world.timer(TimerInput::ScheduleRound);
      }
      assert_eq!(world.state(BETA, &task), TaskState::Assigned, "other deliveries progress");
      assert_eq!(world.orca.distinct_starts(), starts + 1);
      assert_eq!(world.notifier.attempts(), 7, "nothing is sent while the target differs");
      beta = Some(task);
      reload(&mut world, &original);
    }
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
    let (status, spent) = notice_row(&world);
    assert_eq!(status, "failed_retry", "after {} failures", world.notifier.attempts());
    assert!(spent <= 9, "the limit is never exceeded: {spent}");
  }
  world.advance(300);
  world.timer(TimerInput::ScheduleRound);
  for _ in 0..3 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  assert_eq!(world.notifier.attempts(), kinds.len() + 1, "one success, then nothing more");
  let sent = unsafe_notices(&world);
  let [notice] = sent.as_slice() else { panic!("delivered once: {sent:?}") };
  assert_eq!(notice.idempotency_key.as_str(), key);
  assert_eq!(notice.target_bot, "lieutenant");
  let disclosure = notice.body.disclosure().expect("disclosure");
  assert_eq!((&disclosure.path, disclosure.channel), (&prior, worksteal_runtime::EscalationChannel::OrcaMail));
  assert_eq!(notice_row(&world).0, "delivered");
  assert!(world.outbox().iter().all(|(k, ..)| !k.starts_with("dead-letter:")));
}

/// パスを持たない通知の上限と打ち切りは変えない（一時エラーは 10 回、`Malformed` は 1 回で `dead_letter`）。
#[test]
fn sc_018_notices_without_a_path_keep_the_existing_limits() {
  use worksteal_runtime::PortErrorKind::{Malformed, Unavailable};
  let forget = |world: &mut World| {
    world.raw().execute("UPDATE worker_dispatches SET worktree_path = NULL", []).expect("forget the tree");
    world.boot();
  };
  let (mut world, _task, _prior) = unsafe_prior();
  forget(&mut world);
  for _ in 0..10 {
    world.notifier.fail_next(port_error(Unavailable));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  for _ in 0..12 {
    world.advance(300);
    world.timer(TimerInput::ScheduleRound);
  }
  assert_eq!(notice_row(&world), ("dead_letter".to_string(), 10));

  let (mut world, _task, _prior) = unsafe_prior();
  forget(&mut world);
  world.notifier.fail_next(port_error(Malformed));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(notice_row(&world), ("dead_letter".to_string(), 1));
}

/// 型が食い違う保存行で起動が止まっても、診断（stderr の欄・Debug 表示）に保存値のパスを写さない。
#[test]
fn sc_018_a_type_mismatched_row_never_echoes_the_path_in_diagnostics() {
  let root = WorktreePath::parse(std::path::Path::new("/tmp/sc018 secret-tree")).expect("root");
  let (mut world, _task, _prior) = prior_under(Some(root), false);
  world.notifier.fail_next(port_error(worksteal_runtime::PortErrorKind::Unavailable));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let changed = world
    .raw()
    .execute(
      "UPDATE outbox_entries SET payload_json = json_set(payload_json, '$.notice.worktree', \
       json_extract(payload_json, '$.notice.worktree.path')) WHERE idempotency_key LIKE 'notify:%'",
      [],
    )
    .expect("mismatch the type");
  assert_eq!(changed, 1);
  world.core = None;
  let outcome = worksteal_runtime::StartupOutcome::boot(
    &world.config_path(),
    &crate::support::env(),
    crate::support::healthy_budget(),
  );
  let Err(error) = outcome else { panic!("a mismatched row stops the startup") };
  assert_eq!(error.code(), "store_failed");
  for surface in [error.stderr().to_string(), format!("{error:?}")] {
    assert!(!surface.contains("secret-tree"), "{surface}");
    assert!(surface.contains("outbox payload"), "the diagnostic still names the column: {surface}");
  }
}

/// `lieutenant_bot` から来た既定の宛先が無効なら、書いた欄（`lieutenant_bot`）を指す。
#[test]
fn sc_018_a_defaulted_invalid_target_points_at_lieutenant_bot() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let yaml = config_with(&world, None, &[RepoSpec::new(ALPHA, 1)]).replacen(
    "    lieutenant_bot: lieutenant\n",
    "    lieutenant_bot: \"-5\"\n",
    1,
  );
  world.rewrite_config(&yaml);
  let report = world.drive(RuntimeInput::Config(worksteal_runtime::ConfigInput::ReloadRequested));
  let rejected: Vec<String> = report
    .replies
    .iter()
    .filter_map(|reply| match reply {
      | worksteal_runtime::ControlReply::ReloadRejected(violations) => Some(format!("{violations:?}")),
      | _ => None,
    })
    .collect();
  let [violations] = rejected.as_slice() else { panic!("rejected once: {:?}", report.replies) };
  assert!(violations.contains("FieldPath(\"repositories[0].lieutenant_bot\")"), "{violations}");
  assert!(!violations.contains("FieldPath(\"repositories[0].escalation.target_bot\")"), "{violations}");
}

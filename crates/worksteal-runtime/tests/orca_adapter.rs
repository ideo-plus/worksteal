//! `OrcaCliAdapter`・`StartGateClient`・`LieutenantNotifier` を偽の `orca`・`claude-start-gate` で確かめる。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tempfile::TempDir;
use worksteal_domain::{EscalationReason, FencingEpoch, OrcaWorkerStatus};
use worksteal_runtime::{
  AbsoluteProgram, ChildWorktreeLayout, ChildWorktreePlan, DispatchId, EnvVarName, EscalationChannel, GateDenial,
  IdempotencyKey, LieutenantMessage, LieutenantNotice, LieutenantNotifier, LieutenantNotifierPort, ModelName,
  OrcaCaller, OrcaCliAdapter, OrcaPort, OrcaStatusPort, OrcaStatusSample, PortErrorKind, RepoDisplayNames, RepoId,
  StartGateClient, StartGateVerdict, StartReceipt, TaskUlid, WorkerId, WorkerLaunch, WorktreeAssignment, WorktreeBase,
  WorktreeDisclosure, WorktreePath,
};

const TASK: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
const HANDLE: &str = "orca_session_id:00000000-0000-0000-0000-000000000000";
const RUN: &str = "run_test0001";

/// 呼び出しごとに `<verb>.<n>.json`（無ければ `<verb>.json`）を返し、引数と標準入力を記録する偽の `orca`。
/// `<verb>.<n>.code` があればその終了コードで終わる。`worker-list` は `--cursor=X` のとき `worker-list-X.json` を返す。
const FAKE_ORCA: &str = r#"#!/bin/sh
dir='@DIR@'
if [ "$1" = "orchestration" ]; then verb="$2"; else verb="$1-$2"; fi
for arg in "$@"; do
  case "$arg" in --cursor=*) verb="$verb-${arg#--cursor=}" ;; esac
done
n=$(( $(cat "$dir/count-$verb" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$dir/count-$verb"
printf '%s\n' "$*" >> "$dir/calls"
cat > "$dir/stdin-$verb.$n"
base="$dir/$verb.$n"; [ -f "$base.json" ] || base="$dir/$verb"
code=0; [ -f "$base.code" ] && code=$(cat "$base.code")
cat "$base.json" 2>/dev/null
exit "$code"
"#;

struct FakeOrca {
  _dir: TempDir,
  root: PathBuf,
  program: AbsoluteProgram,
}

impl FakeOrca {
  fn new() -> Self {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(dir.path()).expect("canonical");
    let program = write_script(&root.join("orca"), &FAKE_ORCA.replace("@DIR@", &root.display().to_string()));
    Self { _dir: dir, root, program }
  }

  fn reply(&self, name: &str, value: &Value) {
    fs::write(self.root.join(format!("{name}.json")), value.to_string()).expect("reply");
  }

  fn exit_code(&self, name: &str, code: i32) {
    fs::write(self.root.join(format!("{name}.code")), code.to_string()).expect("code");
  }

  fn calls(&self) -> Vec<String> {
    fs::read_to_string(self.root.join("calls")).unwrap_or_default().lines().map(str::to_string).collect()
  }

  fn calls_of(&self, verb: &str) -> Vec<String> {
    self.calls().into_iter().filter(|line| line.split(' ').nth(1) == Some(verb)).collect()
  }

  fn stdin(&self, verb: &str, n: usize) -> String {
    fs::read_to_string(self.root.join(format!("stdin-{verb}.{n}"))).unwrap_or_default()
  }

  fn caller(&self) -> OrcaCaller {
    let env = vec![(EnvVarName::parse("PATH").expect("name"), "/usr/bin:/bin".to_string())];
    OrcaCaller::new(self.program.clone(), HANDLE, env).expect("caller").with_run(RUN).expect("run")
  }

  fn layout(&self) -> ChildWorktreeLayout {
    ChildWorktreeLayout::new(wt(&self.root.join("clone")), wt(&self.root.join("ws")), "ws-steal").expect("layout")
  }

  fn adapter(&self) -> OrcaCliAdapter {
    let gate = StartGateClient::new(self.program.clone(), Vec::new());
    OrcaCliAdapter::new(self.caller(), gate, "claude").expect("adapter").with_repo(repo(), self.layout())
  }
}

fn write_script(path: &Path, body: &str) -> AbsoluteProgram {
  fs::write(path, body).expect("script");
  fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
  AbsoluteProgram::new(path).expect("absolute")
}

fn ok(result: &Value) -> Value {
  json!({"id": "req", "ok": true, "result": result})
}

fn refused(code: &str) -> Value {
  json!({"id": "req", "ok": false, "error": {"code": code, "message": "do not log this text"}})
}

fn wt(path: &Path) -> WorktreePath {
  WorktreePath::parse(path).expect("absolute")
}

fn repo() -> RepoId {
  RepoId::parse("o/r").expect("repo")
}

fn key(epoch: u64) -> IdempotencyKey {
  IdempotencyKey::parse(&format!("spawn:o/r:{TASK}:{epoch}")).expect("key")
}

fn marker(epoch: u64) -> String {
  OrcaCliAdapter::idempotency_marker(&key(epoch))
}

fn launch(epoch: u64, worktree: WorktreeAssignment) -> WorkerLaunch {
  WorkerLaunch {
    issues: Vec::new(),
    pr: None,
    repo: repo(),
    orca_repo_id: "f5a3563f".to_string(),
    worker: WorkerId::parse("w-1").expect("worker"),
    task: TaskUlid::parse(TASK).expect("ulid"),
    epoch: FencingEpoch::new(epoch).expect("epoch"),
    resume: false,
    model: ModelName::parse("claude-opus-5-5").expect("model"),
    worktree,
    idempotency_key: key(epoch),
  }
}

fn tasks(entries: &[(&str, &str)]) -> Value {
  let tasks: Vec<Value> =
    entries.iter().map(|(id, title)| json!({"id": id, "title": title, "status": "dispatched"})).collect();
  ok(&json!({"runId": RUN, "tasks": tasks, "count": tasks.len()}))
}

fn workers(entries: &[(&str, &str)], next: Option<&str>) -> Value {
  let rows: Vec<Value> = entries
    .iter()
    .map(|(dispatch, task)| json!({"dispatchId": dispatch, "taskId": task, "terminalState": "active"}))
    .collect();
  ok(&json!({"workers": rows, "page": {"limit": 100, "hasMore": next.is_some(), "nextCursor": next}}))
}

fn dispatch(text: &str) -> DispatchId {
  DispatchId::parse(text).expect("dispatch")
}

#[test]
fn a_stale_dispatch_on_the_same_worktree_is_never_returned_for_a_new_epoch() {
  let orca = FakeOrca::new();
  let existing = orca.root.join("ws/old-worker-tree");
  let stale_title = format!("{} worksteal o/r {TASK} e1", marker(1));
  orca.reply("task-list", &tasks(&[("task_old", &stale_title)]));
  orca.reply("worker-list", &workers(&[("ctx_old", "task_old")], None));
  orca.reply("worker-start", &ok(&json!({"dispatch": {"id": "ctx_new"}})));

  let mut adapter = orca.adapter();
  let req = launch(2, WorktreeAssignment::Existing(wt(&existing)));
  assert_eq!(
    adapter.lookup_worker(&req.idempotency_key, None, &mut || false).expect("lookup"),
    worksteal_runtime::WorkerLookup::Unconfirmed
  );
  let started = adapter.start_authorized(&req, "claude", &mut || false).expect("started").expect("receipt").into_id();
  assert_eq!(started, dispatch("ctx_new"));

  let starts = orca.calls_of("worker-start");
  assert_eq!(starts.len(), 1);
  let start = starts.first().expect("start call");
  assert!(start.contains(&format!("--from={HANDLE}")) && start.contains(&format!("--run={RUN}")));
  assert!(start.contains(&format!("--task-title={} worksteal o/r {TASK} e2", marker(2))));
  assert!(start.contains(&format!("--worktree=path:{}", existing.display())));
  assert!(
    start.contains("--model=claude-opus-5-5") && start.contains("--spec-file=-") && start.contains("--agent=claude")
  );
  let spec = orca.stdin("worker-start", 1);
  assert!(spec.contains(TASK) && spec.contains("epoch: 2"));
  assert!(orca.calls_of("worker-list").iter().all(|call| !call.contains("--from=")), "worker-list takes no --from");
}

#[test]
fn the_marker_is_a_fixed_length_hash_of_the_key() {
  assert_eq!(marker(1), "ws-idem:203159f514521342aa3a69de");
  assert_eq!(marker(2), "ws-idem:aafb3ec6b09d96453d5daa64");
  for len in [1, 258, 512] {
    let key = IdempotencyKey::parse(&"k".repeat(len)).expect("key");
    assert_eq!(OrcaCliAdapter::idempotency_marker(&key).len(), 32, "{len}");
  }
}

#[test]
fn a_marker_that_only_shares_a_prefix_does_not_match() {
  let orca = FakeOrca::new();
  let raw = format!("ws-idem:spawn:o/r:{TASK}:3");
  orca.reply(
    "task-list",
    &tasks(&[("task_31", &format!("{}0 worksteal", marker(3))), ("task_raw", &format!("{raw} worksteal"))]),
  );
  orca.reply("worker-list", &workers(&[("ctx_31", "task_31"), ("ctx_raw", "task_raw")], None));
  orca.reply("worker-start", &ok(&json!({"dispatchId": "ctx_3"})));
  let mut adapter = orca.adapter();
  let path = wt(&orca.root.join("ws/x"));
  let req = launch(3, WorktreeAssignment::Existing(path));
  assert_eq!(
    adapter.lookup_worker(&req.idempotency_key, None, &mut || false).expect("lookup"),
    worksteal_runtime::WorkerLookup::Unconfirmed
  );
  assert_eq!(
    adapter.start_authorized(&req, "claude", &mut || false).expect("started").expect("receipt").into_id(),
    dispatch("ctx_3")
  );
}

#[test]
fn a_matching_marker_returns_the_existing_dispatch_across_pages_without_starting() {
  let orca = FakeOrca::new();
  orca.reply("task-list", &tasks(&[("task_a", "unrelated"), ("task_m", &format!("{} worksteal", marker(4)))]));
  orca.reply("worker-list", &workers(&[("ctx_a", "task_a")], Some("c2")));
  orca.reply("worker-list-c2", &workers(&[("ctx_m", "task_m")], None));
  let mut adapter = orca.adapter();
  let path = wt(&orca.root.join("ws/x"));
  assert_eq!(
    adapter.start_worker(&launch(4, WorktreeAssignment::Existing(path))).expect("existing"),
    dispatch("ctx_m")
  );
  assert!(orca.calls_of("worker-start").is_empty());
  assert!(orca.calls_of("worker-list").iter().any(|call| call.contains("--cursor=c2")));
}

/// Orca は `task_title` を 77 文字＋`...` に切り詰めて保存する（実測 166 件、REV31-001）。
fn orca_truncated(title: &str) -> String {
  if title.chars().count() <= 80 {
    title.to_string()
  } else {
    format!("{}...", title.chars().take(77).collect::<String>())
  }
}

fn task_title_of(call: &str) -> String {
  let rest = call.split_once("--task-title=").expect("title flag").1;
  rest.split_once(" --agent=").expect("agent flag").0.to_string()
}

#[test]
fn long_keys_and_repo_names_survive_title_truncation_without_a_second_start() {
  let long_repo = RepoId::parse(&format!("{}/{}", "o".repeat(39), "r".repeat(70))).expect("repo");
  for key_len in [258, 512] {
    let base = format!("spawn:{long_repo}:{TASK}:7:");
    let key = IdempotencyKey::parse(&format!("{base}{}", "x".repeat(key_len - base.len()))).expect("key");
    let orca = FakeOrca::new();
    orca.reply("task-list.1", &tasks(&[]));
    orca.reply("worker-start", &ok(&json!({"dispatchId": "ctx_long"})));
    orca.reply("worker-list", &workers(&[("ctx_long", "task_long")], None));
    let mut adapter = orca.adapter().with_repo(long_repo.clone(), orca.layout());
    let target = WorkerLaunch {
      repo: long_repo.clone(),
      issues: Vec::new(),
      pr: None,
      idempotency_key: key.clone(),
      ..launch(7, WorktreeAssignment::Existing(wt(&orca.root.join("ws/long"))))
    };
    assert_eq!(
      adapter.start_authorized(&target, "claude", &mut || false).expect("first").expect("receipt").into_id(),
      dispatch("ctx_long"),
      "{key_len}"
    );

    let sent = task_title_of(orca.calls_of("worker-start").first().expect("start"));
    let marker = OrcaCliAdapter::idempotency_marker(&key);
    assert!(sent.starts_with(&format!("{marker} ")), "{sent}");
    let stored = orca_truncated(&sent);
    assert!(stored.len() < sent.len(), "the fixture must exercise truncation");
    orca.reply("task-list.1", &tasks(&[("task_long", &stored)]));
    assert_eq!(adapter.start_worker(&target).expect("retry"), dispatch("ctx_long"), "{key_len}");
    assert_eq!(orca.calls_of("worker-start").len(), 1, "{key_len}");
  }
}

#[test]
fn task_list_is_read_without_the_full_records() {
  let orca = FakeOrca::new();
  orca.reply("task-list", &tasks(&[]));
  orca.reply("worker-start", &ok(&json!({"dispatchId": "ctx_1"})));
  let req = launch(1, WorktreeAssignment::Existing(wt(&orca.root.join("ws/x"))));
  assert_eq!(
    orca.adapter().lookup_worker(&req.idempotency_key, None, &mut || false).expect("lookup"),
    worksteal_runtime::WorkerLookup::Unconfirmed
  );
  let lists = orca.calls_of("task-list");
  assert!(!lists.is_empty() && lists.iter().all(|call| !call.contains("--full")), "{lists:?}");
}

#[test]
fn an_existing_worktree_outside_the_repository_child_root_is_rejected_before_any_call() {
  let orca = FakeOrca::new();
  let outside = [orca.root.join("ws-extra/x"), orca.root.join("clone"), PathBuf::from("/tmp/elsewhere")];
  for path in outside {
    let error = orca
      .adapter()
      .start_worker(&launch(1, WorktreeAssignment::Existing(wt(&path))))
      .expect_err("outside the child root");
    assert_eq!(error.kind(), PortErrorKind::Rejected, "{}", path.display());
  }
  let unregistered = WorkerLaunch {
    repo: RepoId::parse("o/other").expect("repo"),
    issues: Vec::new(),
    pr: None,
    ..launch(1, WorktreeAssignment::Existing(wt(&orca.root.join("ws/x"))))
  };
  assert_eq!(orca.adapter().start_worker(&unregistered).expect_err("no layout").kind(), PortErrorKind::Rejected);
  assert!(orca.calls().is_empty(), "{:?}", orca.calls());
}

#[test]
fn a_second_matching_dispatch_stops_the_scan() {
  let orca = FakeOrca::new();
  orca.reply("task-list", &tasks(&[("task_m", &marker(5))]));
  orca.reply("worker-list", &workers(&[("ctx_1", "task_m"), ("ctx_2", "task_m")], Some("c2")));
  orca.reply("worker-list-c2", &workers(&[], None));
  let error = orca
    .adapter()
    .start_worker(&launch(5, WorktreeAssignment::Existing(wt(&orca.root.join("ws/x")))))
    .expect_err("two dispatches");
  assert_eq!(error.kind(), PortErrorKind::LookupHeld(worksteal_runtime::LookupCause::Ambiguous));
  assert!(orca.calls_of("worker-list").iter().all(|call| !call.contains("--cursor=")));
  assert!(orca.calls_of("worker-start").is_empty());
}

#[test]
fn undecidable_lookups_never_start_a_worker() {
  let cases: [(&str, Value, Value); 3] = [
    ("two dispatches", tasks(&[("task_m", &marker(5))]), workers(&[("ctx_1", "task_m"), ("ctx_2", "task_m")], None)),
    ("task without dispatch", tasks(&[("task_m", &marker(5))]), workers(&[], None)),
    ("task-list refused", refused("run_required"), workers(&[], None)),
  ];
  for (name, task_list, worker_list) in cases {
    let orca = FakeOrca::new();
    orca.reply("task-list", &task_list);
    orca.reply("worker-list", &worker_list);
    let mut adapter = orca.adapter();
    let error =
      adapter.start_worker(&launch(5, WorktreeAssignment::Existing(wt(&orca.root.join("ws/x"))))).expect_err(name);
    assert!(matches!(error.kind(), PortErrorKind::LookupHeld(_)), "{name}: {:?}", error.kind());
    assert!(!error.detail().contains("do not log this text"), "{name}");
    assert!(orca.calls_of("worker-start").is_empty(), "{name}");
  }
}

#[test]
fn a_lost_start_response_is_recovered_from_the_listing() {
  let orca = FakeOrca::new();
  orca.reply("task-list.1", &tasks(&[("task_new", &marker(6))]));
  orca.reply("worker-list", &workers(&[("ctx_new", "task_new")], None));
  orca.reply("worker-start", &ok(&json!({"receipt": "no id here"})));
  let plan = ChildWorktreePlan {
    repo: repo(),
    base: WorktreeBase::DefaultBranch,
    task: TaskUlid::parse(TASK).expect("ulid"),
    epoch: FencingEpoch::new(6).expect("epoch"),
  };
  let mut adapter = orca.adapter();
  assert_eq!(
    adapter
      .start_authorized(&launch(6, WorktreeAssignment::NewChild(plan)), "claude", &mut || false)
      .expect("recovered"),
    Some(StartReceipt::Located(dispatch("ctx_new")))
  );
  let start = orca.calls_of("worker-start").first().cloned().expect("start");
  assert!(start.contains(&format!("--worktree=path:{}", orca.root.join("ws/ws-steal-q69g5fav-e6").display())));
}

#[test]
fn worker_status_reads_the_full_projection() {
  let orca = FakeOrca::new();
  orca.reply(
    "worker-show",
    &ok(&json!({"projection": {
    "stage": {"worker": "ready", "activity": "working", "backgroundWait": {"since": 1, "commands": ["x"]}},
    "outcome": "in_progress", "liveness": {"verdict": "live"}}})),
  );
  let mut adapter = orca.adapter();
  let status = adapter.worker_status(&dispatch("ctx_1")).expect("status");
  assert_eq!(status, OrcaStatusSample::Known(OrcaWorkerStatus::Working));
  let call = orca.calls_of("worker-show").first().cloned().expect("call");
  assert!(call.contains("--dispatch=ctx_1") && call.contains("--full") && !call.contains("--from="));

  let refused_orca = FakeOrca::new();
  refused_orca.reply("worker-show", &refused("unknown_dispatch"));
  refused_orca.exit_code("worker-show", 1);
  let error = refused_orca.adapter().worker_status(&dispatch("ctx_1")).expect_err("refused");
  assert_eq!(error.kind(), PortErrorKind::Rejected);
  assert!(error.detail().contains("unknown_dispatch") && !error.detail().contains("do not log"));
}

#[test]
fn stop_worker_is_idempotent_only_when_the_agent_is_proven_gone() {
  let stopped = FakeOrca::new();
  stopped.reply("worker-stop", &ok(&json!({"processAction": "closed_agent_terminal"})));
  stopped.adapter().stop_worker(&dispatch("ctx_1")).expect("stopped");

  let already = FakeOrca::new();
  already.reply("worker-stop", &refused("dispatch_not_active"));
  already.exit_code("worker-stop", 1);
  already
    .reply("worker-show", &ok(&json!({"projection": {"liveness": {"verdict": "exited"}, "outcome": "succeeded"}})));
  already.adapter().stop_worker(&dispatch("ctx_1")).expect("already stopped is ok");

  let unknown = FakeOrca::new();
  unknown.reply("worker-stop", &ok(&json!({"processAction": "stop_unknown"})));
  unknown.exit_code("worker-stop", 1);
  unknown.reply("worker-show", &ok(&json!({"projection": {"liveness": {"verdict": "live"}}})));
  let err = unknown.adapter().stop_worker(&dispatch("ctx_1")).expect_err("stop_unknown must error");
  assert_eq!(err.kind(), PortErrorKind::StopUnknown);
}

#[test]
fn caller_check_and_repo_names_use_the_cli() {
  let orca = FakeOrca::new();
  orca.reply("run-current", &ok(&json!({"runId": null})));
  orca.reply("repo-list", &ok(&json!({"repos": [{"id": "f5a3563f", "displayName": "worksteal"}]})));
  let caller = orca.caller();
  caller.verify_caller().expect("alive");
  assert!(orca.calls_of("run-current").iter().any(|c| c.contains(&format!("--from={HANDLE}"))));
  let names = RepoDisplayNames::load(&caller).expect("names");
  assert_eq!(names.display_name("f5a3563f"), Some("worksteal"));

  let dead = FakeOrca::new();
  dead.reply("run-current", &refused("stable_pane_required"));
  dead.exit_code("run-current", 1);
  assert_eq!(dead.caller().verify_caller().expect_err("dead").kind(), PortErrorKind::Rejected);
}

#[test]
fn start_gate_passes_the_display_name_and_fails_closed() {
  let dir = tempfile::tempdir().expect("tempdir");
  let root = fs::canonicalize(dir.path()).expect("canonical");
  let script = format!(
    "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{0}/calls'\ncase \"$1\" in\n  check) cat '{0}/out'; exit \"$(cat '{0}/code')\" ;;\n  record-start) echo recorded ;;\nesac\n",
    root.display()
  );
  let gate_program = write_script(&root.join("claude-start-gate"), &script);
  let names =
    RepoDisplayNames::parse(&json!({"repos": [{"id": "f5a3563f", "displayName": "worksteal"}]})).expect("names");
  let gate = StartGateClient::new(gate_program, Vec::new()).with_repo(repo(), "f5a3563f", &names).with_repo(
    RepoId::parse("o/unregistered").expect("repo"),
    "missing",
    &names,
  );

  let verdict = |out: &str, code: i32| {
    fs::write(root.join("out"), out).expect("out");
    fs::write(root.join("code"), code.to_string()).expect("code");
    gate.check(&repo())
  };
  assert_eq!(verdict("OK: 全体 1/8 本\n", 0), StartGateVerdict::Allowed);
  assert_eq!(verdict("NG: 前の起動から 3 秒（60 秒あける）\n", 1), StartGateVerdict::Denied(GateDenial::MinGap));
  assert_eq!(verdict("usage\n", 2), StartGateVerdict::Denied(GateDenial::GateFailed));
  gate.record_start(&repo()).expect("recorded");
  let calls = fs::read_to_string(root.join("calls")).expect("calls");
  assert!(calls.lines().all(|line| line.ends_with("--repo worksteal")), "{calls}");
  assert!(calls.lines().any(|line| line.starts_with("record-start ")));

  let unregistered = RepoId::parse("o/unregistered").expect("repo");
  assert_eq!(gate.check(&unregistered), StartGateVerdict::Denied(GateDenial::GateFailed));
  assert!(gate.record_start(&unregistered).is_err());
  assert_eq!(fs::read_to_string(root.join("calls")).expect("calls").lines().count(), 4);
}

#[test]
fn orca_mail_sends_the_key_first_through_stdin_without_secrets() {
  let orca = FakeOrca::new();
  orca.reply("send", &ok(&json!({"messageId": "msg_1"})));
  let mut notifier = LieutenantNotifier::new(Some(orca.caller()), Box::new(std::io::sink()))
    .with_channel(repo(), EscalationChannel::OrcaMail);
  let message = LieutenantMessage {
    channel: None,
    idempotency_key: IdempotencyKey::parse(&format!("notify:o/r:{TASK}:UnpushedDiffUnsafe:3")).expect("key"),
    repo: repo(),
    target_bot: "worksteal中将".to_string(),
    body: LieutenantNotice::Escalated {
      task: TaskUlid::parse(TASK).expect("ulid"),
      reason: EscalationReason::UnpushedDiffUnsafe,
      pr: None,
      unclosed_issues: Vec::new(),
      worktree: None,
    },
  };
  notifier.deliver(&message).expect("sent");
  let call = orca.calls_of("send").first().cloned().expect("send call");
  assert!(
    call.contains("--to=bot:worksteal中将") && call.contains("--type=escalation") && call.contains("--body-file=-")
  );
  assert!(call.contains(&format!("--from={HANDLE}")) && !call.contains("--run="));
  assert!(!call.contains("notify:o/r"), "the key travels in the body, not the argv");
  let body = orca.stdin("send", 1);
  assert!(body.starts_with(&format!("idempotency_key: notify:o/r:{TASK}:UnpushedDiffUnsafe:3\n")), "{body}");

  let unsafe_bot = LieutenantMessage { target_bot: "-x".to_string(), ..message };
  assert_eq!(notifier.deliver(&unsafe_bot).expect_err("unsafe").kind(), PortErrorKind::Rejected);
  assert_eq!(orca.calls_of("send").len(), 1);
}

#[derive(Clone, Default)]
struct Sink(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

impl std::io::Write for Sink {
  fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
    self.0.borrow_mut().extend_from_slice(buf);
    Ok(buf.len())
  }

  fn flush(&mut self) -> std::io::Result<()> {
    Ok(())
  }
}

fn disclosed(channel: EscalationChannel, path: &str) -> LieutenantMessage {
  LieutenantMessage {
    channel: None,
    idempotency_key: IdempotencyKey::parse(&format!("notify:o/r:{TASK}:UnpushedDiffUnsafe:3:0")).expect("key"),
    repo: repo(),
    target_bot: "worksteal中将".to_string(),
    body: LieutenantNotice::Escalated {
      task: TaskUlid::parse(TASK).expect("ulid"),
      reason: EscalationReason::UnpushedDiffUnsafe,
      pr: None,
      unclosed_issues: Vec::new(),
      worktree: Some(WorktreeDisclosure { path: wt(Path::new(path)), channel }),
    },
  }
}

/// SC-018：パスは標準入力の本文の 1 行にだけ載り、引数・件名・`stdout` の経路には出ない。
#[test]
fn sc_018_the_worktree_path_travels_only_in_the_orca_mail_body() {
  let path = "/tmp/ws 83\nrepo: evil/x";
  let orca = FakeOrca::new();
  orca.reply("send", &ok(&json!({"messageId": "msg_1"})));
  let sink = Sink::default();
  let mut notifier = LieutenantNotifier::new(Some(orca.caller()), Box::new(sink.clone()))
    .with_channel(repo(), EscalationChannel::OrcaMail);
  notifier.deliver(&disclosed(EscalationChannel::OrcaMail, path)).expect("sent");
  let [call] = orca.calls_of("send").try_into().expect("one send");
  assert!(
    call.contains("--to=bot:worksteal中将") && call.contains("--subject=worksteal: タスクをエスカレーションしました")
  );
  assert!(!call.contains("ws 83") && !call.contains("evil"), "{call}");
  let body = orca.stdin("send", 1);
  assert!(body.contains("worktree_path: \"/tmp/ws 83\\nrepo: evil/x\"\n"), "{body}");
  assert_eq!(body.lines().filter(|line| line.starts_with("repo: ")).count(), 1, "{body}");
  assert!(sink.0.borrow().is_empty());

  let stdout = Sink::default();
  let mut notifier =
    LieutenantNotifier::new(None, Box::new(stdout.clone())).with_channel(repo(), EscalationChannel::Stdout);
  notifier.deliver(&disclosed(EscalationChannel::Stdout, path)).expect("written");
  let line = String::from_utf8(stdout.0.borrow().clone()).expect("utf8");
  assert_eq!(line.matches('\n').count(), 1);
  assert!(!line.contains("ws 83") && !line.contains("worktree"), "{line}");
}

/// SC-018：開示を持つ通知は生成時の経路でだけ送る。登録が違う・ない場合は送らずに失敗し、既定の経路へ振り替えない。
#[test]
fn sc_018_a_disclosed_notice_is_never_rerouted() {
  let orca = FakeOrca::new();
  orca.reply("send", &ok(&json!({"messageId": "msg_1"})));
  let sink = Sink::default();
  let unregistered = LieutenantMessage {
    repo: RepoId::parse("o/removed").expect("repo"),
    ..disclosed(EscalationChannel::OrcaMail, "/tmp/ws-83")
  };
  let cases = [
    (Some(EscalationChannel::Stdout), disclosed(EscalationChannel::OrcaMail, "/tmp/ws-83")),
    (Some(EscalationChannel::OrcaMail), disclosed(EscalationChannel::Stdout, "/tmp/ws-83")),
    (Some(EscalationChannel::OrcaMail), unregistered),
  ];
  for (registered, message) in cases {
    let mut notifier = LieutenantNotifier::new(Some(orca.caller()), Box::new(sink.clone()));
    if let Some(channel) = registered {
      notifier = notifier.with_channel(repo(), channel);
    }
    let error = notifier.deliver(&message).expect_err("not rerouted");
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    assert!(!error.detail().contains("ws-83"));
  }
  assert!(orca.calls_of("send").is_empty());
  assert!(sink.0.borrow().is_empty());
}

fn config_accepts_target(name: &str) -> bool {
  let yaml = format!(
    "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\nstorage:\n  sqlite_path: /var/lib/worksteal/s.db\n\
     webhook:\n  secret_env: WORKSTEAL_WEBHOOK_SECRET\nrepositories:\n  - repo: o/r\n    \
     orca_repo_id: 00000000-0000-4000-8000-000000000000\n    local_clone_path: /srv/repos/r0\n    \
     lieutenant_bot: lieutenant\n    max_workers: 1\n    allowed_agents: [antigravity]\n    \
     allowed_models: [gemini-4-neon-medium]\n    forbidden_models: [\"*high*\"]\n    escalation:\n      \
     target_bot: {}\n",
    serde_json::to_string(name).expect("yaml string")
  );
  let env = worksteal_runtime::EnvSnapshot::from_names(["WORKSTEAL_WEBHOOK_SECRET"]);
  worksteal_runtime::ValidatedConfig::from_yaml(yaml.as_bytes(), &env).is_ok()
}

/// SC-018：設定が受け付ける宛先の名前と、送信側が送れる名前を一致させる（受理した宛先が配送で拒否されない）。
#[test]
fn sc_018_config_and_sender_agree_on_target_bot_names() {
  let long = "a".repeat(65);
  let names =
    ["worksteal中将", "Orca-Bot_1", "worksteal 中将", "-bot", "tab\tbot", "line\nbot", "\u{7f}bot", long.as_str()];
  for name in names {
    let orca = FakeOrca::new();
    orca.reply("send", &ok(&json!({"messageId": "msg_1"})));
    let mut notifier = LieutenantNotifier::new(Some(orca.caller()), Box::new(std::io::sink()))
      .with_channel(repo(), EscalationChannel::OrcaMail);
    let message =
      LieutenantMessage { target_bot: name.to_string(), ..disclosed(EscalationChannel::OrcaMail, "/tmp/ws-83") };
    let sent = notifier.deliver(&message).is_ok();
    assert_eq!(config_accepts_target(name), sent, "{name:?}: config and sender disagree");
  }
}

/// SC-018：偽の Orca の `ok:false` は `Rejected` になり、失敗の内容にパスを写さない。
#[test]
fn sc_018_orca_ok_false_is_rejected_without_the_path() {
  let orca = FakeOrca::new();
  orca.reply("send", &refused("bot_not_found"));
  let mut notifier = LieutenantNotifier::new(Some(orca.caller()), Box::new(std::io::sink()))
    .with_channel(repo(), EscalationChannel::OrcaMail);
  let error = notifier.deliver(&disclosed(EscalationChannel::OrcaMail, "/tmp/ws 83")).expect_err("refused");
  assert_eq!(error.kind(), PortErrorKind::Rejected);
  assert!(!error.detail().contains("ws 83"), "{}", error.detail());
  assert_eq!(orca.calls_of("send").len(), 1);
}

/// 題名を読めない task は印の有無を判別できないので、起動せずに `Unavailable` を返す。
#[test]
fn a_task_without_a_readable_title_is_undecidable() {
  let orca = FakeOrca::new();
  for row in [json!({"id": "task_m"}), json!({"id": "task_m", "title": 7})] {
    orca.reply("task-list", &ok(&json!({"runId": RUN, "tasks": [row], "count": 1})));
    orca.reply("worker-list", &workers(&[], None));
    let mut adapter = orca.adapter();
    let path = wt(&orca.root.join("ws/x"));
    let error = adapter.start_worker(&launch(5, WorktreeAssignment::Existing(path))).expect_err("undecidable");
    assert_eq!(error.kind(), PortErrorKind::LookupHeld(worksteal_runtime::LookupCause::Malformed));
  }
  assert!(orca.calls_of("worker-start").is_empty());
}

/// 続きがあると言いながら cursor が無いページで照合を打ち切らない。`hasMore` が真偽値でないページも同じ。
#[test]
fn a_page_with_more_results_but_no_cursor_is_undecidable() {
  for (page, expected_cause) in [
    (json!({"hasMore": true, "nextCursor": null}), worksteal_runtime::LookupCause::Unconfirmed),
    (json!({"hasMore": "no"}), worksteal_runtime::LookupCause::Malformed),
    (json!({}), worksteal_runtime::LookupCause::Malformed),
  ] {
    let orca = FakeOrca::new();
    orca.reply("task-list", &tasks(&[("task_m", &format!("{} worksteal", marker(6)))]));
    let row = json!({"dispatchId": "ctx_m", "taskId": "task_m", "terminalState": "active"});
    orca.reply("worker-list", &ok(&json!({"workers": [row], "page": page})));
    let mut adapter = orca.adapter();
    let path = wt(&orca.root.join("ws/x"));
    let error = adapter.start_worker(&launch(6, WorktreeAssignment::Existing(path))).expect_err("incomplete");
    assert_eq!(error.kind(), PortErrorKind::LookupHeld(expected_cause), "{page}");
    assert!(orca.calls_of("worker-start").is_empty());
  }
}

/// `worker-start` が JSON でない応答を返しても、起動した可能性があるので印の dispatch を探してから返す。
#[test]
fn a_malformed_start_response_recovers_the_marked_dispatch() {
  let orca = FakeOrca::new();
  orca.reply("task-list.1", &tasks(&[("task_m", &format!("{} worksteal", marker(7)))]));
  orca.reply("worker-list", &workers(&[("ctx_m", "task_m")], None));
  fs::write(orca.root.join("worker-start.json"), "started, but not JSON").expect("reply");
  let mut adapter = orca.adapter();
  let path = wt(&orca.root.join("ws/x"));
  assert_eq!(
    adapter
      .start_authorized(&launch(7, WorktreeAssignment::Existing(path)), "claude", &mut || false)
      .expect("recovered")
      .expect("receipt")
      .into_id(),
    dispatch("ctx_m")
  );
  assert_eq!(orca.calls_of("worker-start").len(), 1);
}

/// PR #42 CR #14：起動指示文に担当の Issue・PR と、`--socket` 付きの報告コマンドを書く（本文・秘密は書かない）。
#[test]
fn the_spec_names_the_assigned_issues_pr_and_report_commands() {
  let orca = FakeOrca::new();
  let socket = worksteal_runtime::SocketPath::for_work_dir("/var/lib/worksteal").expect("socket");
  let adapter = orca.adapter().with_control_socket(socket);
  let mut assigned = launch(3, WorktreeAssignment::Existing(wt(&orca.root.join("ws/x"))));
  assigned.issues = vec![
    worksteal_domain::IssueNumber::new(12).expect("issue"),
    worksteal_domain::IssueNumber::new(15).expect("issue"),
  ];
  assigned.pr = Some(worksteal_domain::PrNumber::new(40).expect("pr"));
  let spec = adapter.spec_text(&assigned);
  assert!(spec.contains("issues: #12, #15") && spec.contains("pr: #40"), "{spec}");
  let target = format!("--socket '/var/lib/worksteal/worksteal.sock' --repo o/r --task {TASK} --epoch 3");
  assert!(spec.contains(&format!("worksteal report-status {target} --pr <番号>")), "{spec}");
  assert!(spec.contains(&format!("worksteal report-complete {target}")), "{spec}");
  let bare = orca.adapter().spec_text(&launch(1, WorktreeAssignment::Existing(wt(&orca.root.join("ws/x")))));
  assert!(bare.contains("issues: なし") && bare.contains("pr: なし") && !bare.contains("--socket"), "{bare}");
}

/// REV46-014：`work_dir` に空白や単一引用符があっても、`--socket` の値は POSIX シェルで 1 つの引数のまま渡る。
#[test]
fn the_report_socket_is_single_quoted_for_posix_shells() {
  let orca = FakeOrca::new();
  let socket = worksteal_runtime::SocketPath::for_work_dir("/srv/x/Application Support/it's").expect("socket");
  let spec = orca
    .adapter()
    .with_control_socket(socket)
    .spec_text(&launch(3, WorktreeAssignment::Existing(wt(&orca.root.join("ws/x")))));
  let quoted = "--socket '/srv/x/Application Support/it'\\''s/worksteal.sock' --repo";
  assert!(spec.contains(quoted), "{spec}");
  let line = spec.lines().find(|line| line.contains("report-complete")).expect("report line");
  let command = line.split('`').nth(1).expect("quoted command");
  let output = std::process::Command::new("/bin/sh")
    .arg("-c")
    .arg(format!("set -- {}; printf '%s\\n' \"$3\"", command.trim_start_matches("worksteal ")))
    .output()
    .expect("sh");
  let third = String::from_utf8(output.stdout).expect("utf8");
  assert_eq!(third.trim_end(), "/srv/x/Application Support/it's/worksteal.sock");
}

#[test]
fn stop_seen_after_task_list_prevents_worker_start() {
  let orca = FakeOrca::new();
  orca.reply("task-list", &tasks(&[]));
  orca.reply("worker-start", &ok(&json!({"dispatchId": "ctx_unexpected"})));
  let target = WorktreeAssignment::Existing(wt(&orca.root.join("ws/child")));
  let mut adapter = orca.adapter();
  let mut stop = || !orca.calls_of("task-list").is_empty();
  assert_eq!(adapter.start_worker_until(&launch(1, target), &mut stop).expect("checked"), None);
  assert_eq!(orca.calls_of("task-list").len(), 1);
  assert!(orca.calls_of("worker-start").is_empty());
}

#[test]
fn recovery_requires_the_marked_dispatch_to_have_exited() {
  let orca = FakeOrca::new();
  let marker = marker(1);
  orca.reply("task-list", &tasks(&[("t1", &marker)]));
  orca.reply("worker-list", &workers(&[("ctx_prior", "t1")], None));
  for verdict in ["live", "unknown"] {
    orca.reply("worker-show", &ok(&json!({"projection":{"liveness":{"verdict":verdict},"outcome":"succeeded"}})));
    assert!(OrcaCliAdapter::reconcile_worker(&orca.caller(), &key(1), None).is_err());
  }
  orca.reply("worker-show", &ok(&json!({"projection":{"liveness":{"verdict":"exited"}}})));
  let known = dispatch("ctx_prior");
  assert_eq!(OrcaCliAdapter::reconcile_worker(&orca.caller(), &key(1), Some(&known)).expect("exit"), Some(known));
  assert!(OrcaCliAdapter::reconcile_worker(&orca.caller(), &key(1), Some(&dispatch("ctx_other"))).is_err());
  orca.reply("task-list", &ok(&json!({"runId":RUN,"count":0,"tasks":[],"page":{"hasMore":true}})));
  assert!(OrcaCliAdapter::reconcile_worker(&orca.caller(), &key(1), None).is_err());
  assert!(orca.calls_of("worker-start").is_empty());
}

#[test]
fn an_unread_task_list_cursor_prevents_start_and_offline_acknowledgement() {
  let orca = FakeOrca::new();
  let mut adapter = orca.adapter();
  let target = WorktreeAssignment::Existing(wt(&orca.root.join("ws/child")));
  for meta in [
    json!({"nextCursor":"next"}),
    json!({"page":{"nextCursor":"next"}}),
    json!({"page":{"hasMore":false,"nextCursor":"next"}}),
  ] {
    let mut listed = json!({"runId":RUN,"count":0,"tasks":[]});
    listed.as_object_mut().unwrap().extend(meta.as_object().unwrap().clone());
    orca.reply("task-list", &ok(&listed));
    assert_eq!(
      adapter.start_worker(&launch(1, target.clone())).unwrap_err().kind(),
      PortErrorKind::LookupHeld(worksteal_runtime::LookupCause::Unconfirmed)
    );
    assert!(OrcaCliAdapter::reconcile_worker(&orca.caller(), &key(1), None).is_err());
  }
  assert!(orca.calls_of("worker-start").is_empty());
}

#[test]
fn a_complete_worker_list_still_returns_its_dispatch_when_stop_arrives() {
  let orca = FakeOrca::new();
  orca.reply("task-list", &tasks(&[("old", &marker(1))]));
  orca.reply("worker-list", &workers(&[("ctx_known", "old")], None));
  let target = WorktreeAssignment::Existing(wt(&orca.root.join("ws/child")));
  let mut stop = || !orca.calls_of("worker-list").is_empty();
  assert_eq!(
    orca.adapter().start_worker_until(&launch(1, target), &mut stop).unwrap(),
    Some(StartReceipt::LocatedAtStop(dispatch("ctx_known")))
  );
  assert!(orca.calls_of("worker-start").is_empty());
}

#[test]
fn authorized_send_uses_the_selected_agent_without_another_external_lookup() {
  let fake = FakeOrca::new();
  fake.reply("worker-start", &ok(&json!({"dispatchId": "ctx_1"})));
  let prepared = launch(1, WorktreeAssignment::Existing(wt(&fake.root.join("ws/x"))));
  let response = fake.adapter().start_authorized(&prepared, "selected-agent", &mut || false).unwrap();
  assert_eq!(response, Some(StartReceipt::Direct(dispatch("ctx_1"))));
  let [call]: [String; 1] = fake.calls().try_into().expect("only the authorized send");
  assert!(call.contains("orchestration worker-start ") && call.contains("--agent=selected-agent"));
}

#[test]
fn review43_unknown_start_error_keeps_reconciliation() {
  let fake = FakeOrca::new();
  fake.reply("worker-start", &refused("dispatch_outcome_unknown"));
  fake.reply("task-list", &tasks(&[]));
  let prepared = launch(1, WorktreeAssignment::Existing(wt(&fake.root.join("ws/x"))));
  let error = fake.adapter().start_authorized(&prepared, "claude", &mut || false).unwrap_err();
  assert_eq!(error.kind(), PortErrorKind::StartUnconfirmed);
  assert_eq!(fake.calls_of("worker-start").len(), 1);
}

#[test]
fn sc_035_stop_unknown_returns_dedicated_kind_and_reconcile_stop_never_treats_empty_as_absent() {
  let unknown = FakeOrca::new();
  unknown.reply("worker-stop", &ok(&json!({"processAction": "stop_unknown"})));
  unknown.reply("worker-show", &ok(&json!({"projection": {"liveness": {"verdict": "live"}}})));
  let err = unknown.adapter().stop_worker(&dispatch("ctx_1")).expect_err("stop_unknown must error");
  assert_eq!(err.kind(), PortErrorKind::StopUnknown);
  assert!(!unknown.adapter().is_worker_exited(&dispatch("ctx_1")).expect("show"));
  unknown.reply("worker-show", &ok(&json!({"projection": {"liveness": {"verdict": "exited"}}})));
  assert!(unknown.adapter().is_worker_exited(&dispatch("ctx_1")).expect("exited"));

  let rec = FakeOrca::new();
  rec.reply("task-list", &tasks(&[]));
  assert_eq!(
    OrcaCliAdapter::reconcile_stop(&rec.caller(), &key(1)).expect_err("empty listing is unconfirmed").kind(),
    PortErrorKind::LookupHeld(worksteal_runtime::LookupCause::Unconfirmed)
  );
  rec.reply("task-list", &tasks(&[("t_stop", &marker(1))]));
  rec.reply("worker-list", &workers(&[("ctx_old", "t_stop")], None));
  rec.reply("worker-show", &ok(&json!({"projection": {"liveness": {"verdict": "live"}}})));
  assert_eq!(
    OrcaCliAdapter::reconcile_stop(&rec.caller(), &key(1)).expect("identified"),
    worksteal_runtime::StopReconciliation::Identified(dispatch("ctx_old"))
  );
  rec.reply("worker-show", &ok(&json!({"projection": {"liveness": {"verdict": "exited"}}})));
  assert_eq!(
    OrcaCliAdapter::reconcile_stop(&rec.caller(), &key(1)).expect("exited"),
    worksteal_runtime::StopReconciliation::Exited(dispatch("ctx_old"))
  );
}

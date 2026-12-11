//! 制御ソケットの符号化と、実 Unix ドメインソケットでの受信口・クライアント（段 3e-1、設計書 §4.2・§4.3）。

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;

use serde_json::json;
use worksteal_domain::{DomainError, IssueNumber, PrNumber, PriorityTier, RestrictedAction};
use worksteal_runtime::{
  ControlClient, ControlClientError, ControlCommand, ControlErrorCode, ControlRequest, ControlResponse,
  ControlSocketServer, InstanceLock, RepoId, SocketPath, TaskUlid,
};

const TASK: &str = "01JF0000000000000000000000";

fn repo() -> RepoId {
  RepoId::parse("o/r").expect("repo")
}

fn task() -> TaskUlid {
  TaskUlid::parse(TASK).expect("ulid")
}

fn every_command() -> Vec<ControlCommand> {
  vec![
    ControlCommand::Enqueue {
      repo: repo(),
      issues: vec![IssueNumber::new(3).expect("i"), IssueNumber::new(4).expect("i")],
      parent_issue: Some(IssueNumber::new(1).expect("i")),
      priority: PriorityTier::BugFirst,
    },
    ControlCommand::Exclude { repo: repo(), task: task() },
    ControlCommand::Unexclude { repo: repo(), task: task() },
    ControlCommand::Reprioritize { repo: repo(), task: task(), priority: PriorityTier::MergeQueueRecovery },
    ControlCommand::CompleteTask { repo: repo(), task: task() },
    ControlCommand::RecoverTask { repo: repo(), task: task() },
    ControlCommand::Pause { repo: None },
    ControlCommand::Resume { repo: Some(repo()) },
    ControlCommand::Reload,
    ControlCommand::Status { repo: None },
    ControlCommand::VerifyEpoch { repo: repo(), task: task(), epoch: 7 },
    ControlCommand::ReportComplete { repo: repo(), task: task(), epoch: 7 },
    ControlCommand::ReportStatus {
      repo: repo(),
      task: task(),
      epoch: 7,
      pr: Some(PrNumber::new(9).expect("pr")),
      request_action: Some(RestrictedAction::ForcePush),
    },
  ]
}

#[test]
fn all_thirteen_commands_round_trip_through_one_line() {
  let commands = every_command();
  assert_eq!(commands.len(), 13);
  for (index, command) in commands.into_iter().enumerate() {
    let request = ControlRequest { id: format!("req-{index}"), command };
    let line = request.encode();
    assert!(!line.contains('\n'));
    assert_eq!(ControlRequest::decode(line.as_bytes()), Ok(request));
  }
}

#[test]
fn decoding_keeps_version_command_and_argument_errors_apart() {
  let decode = |value: serde_json::Value| ControlRequest::decode(value.to_string().as_bytes()).map(|_| ());
  let id = Some("a".to_string());
  assert_eq!(ControlRequest::decode(b"{not json"), Err((None, ControlErrorCode::MalformedRequest)));
  assert_eq!(decode(json!({"v":2,"id":"a","cmd":"nope"})), Err((id.clone(), ControlErrorCode::UnsupportedVersion)));
  assert_eq!(decode(json!({"id":"a","cmd":"status"})), Err((id.clone(), ControlErrorCode::UnsupportedVersion)));
  assert_eq!(decode(json!({"v":1,"id":"a","cmd":"nope"})), Err((id.clone(), ControlErrorCode::UnknownCommand)));
  assert_eq!(decode(json!({"v":1,"cmd":"status"})), Err((None, ControlErrorCode::MalformedRequest)));
  let malformed = [
    json!({"v":1,"id":"a","cmd":"status","extra":1}),
    json!({"v":1,"id":"a","cmd":"status","args":{"repo":"o/r","x":1}}),
    json!({"v":1,"id":"a","cmd":"verify_epoch","args":{"repo":"o/r","task":TASK}}),
    json!({"v":1,"id":"a","cmd":"verify_epoch","args":{"repo":"o/r","task":"short","epoch":1}}),
    json!({"v":1,"id":"a","cmd":"enqueue","args":{"repo":"o/r","issues":[3,3]}}),
    json!({"v":1,"id":"a","cmd":"enqueue","args":{"repo":"o/r","issues":[]}}),
    json!({"v":1,"id":"a","cmd":"enqueue","args":{"repo":"o/r","issues":[0]}}),
    json!({"v":1,"id":"a","cmd":"reprioritize","args":{"repo":"o/r","task":TASK,"priority":"urgent"}}),
    json!({"v":1,"id":"a","cmd":"report_status","args":{"repo":"o/r","task":TASK,"epoch":1,"request_action":"push"}}),
  ];
  for value in malformed {
    assert_eq!(decode(value.clone()), Err((id.clone(), ControlErrorCode::MalformedRequest)), "{value}");
  }
}

#[test]
fn responses_carry_fixed_messages_and_decode_strictly() {
  let ok = ControlResponse::ok("a".into(), json!({"verified": true}));
  assert_eq!(ok.encode(), r#"{"id":"a","ok":true,"result":{"verified":true},"v":1}"#);
  let rejected = ControlResponse::error(Some("a".into()), ControlErrorCode::Domain(DomainError::StaleEpoch));
  let line = rejected.encode();
  assert!(line.contains(r#""code":"StaleEpoch""#), "{line}");
  assert_eq!(ControlResponse::decode(line.as_bytes()), Ok(rejected));
  assert_eq!(
    ControlResponse::decode(br#"{"v":2,"id":"a","ok":true,"result":{}}"#),
    Err(ControlClientError::VersionMismatch)
  );
  assert_eq!(ControlResponse::decode(b"garbage"), Err(ControlClientError::Malformed));
}

/// macOS の `AF_UNIX` 上限 103 バイトに収まるよう、短い一時ディレクトリを使う。
fn short_dir() -> tempfile::TempDir {
  tempfile::Builder::new().prefix("ws").tempdir_in("/tmp").expect("tempdir")
}

fn socket_in(dir: &tempfile::TempDir) -> SocketPath {
  SocketPath::for_work_dir(&dir.path().join("w").display().to_string()).expect("short path")
}

#[test]
fn the_server_creates_a_private_dir_and_socket_and_answers_one_request() {
  let dir = short_dir();
  let path = socket_in(&dir);
  let server = ControlSocketServer::bind(&path).expect("bind");
  let mode = |p: &std::path::Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
  assert_eq!(mode(path.dir()), 0o700);
  assert_eq!(mode(path.as_path()), 0o600);
  let serving = thread::spawn(move || {
    server
      .serve_one(|decoded| {
        let request = decoded.expect("decoded");
        assert!(matches!(request.command, ControlCommand::VerifyEpoch { epoch: 7, .. }));
        ControlResponse::ok(request.id, json!({"verified": true}))
      })
      .expect("serve");
    server
  });
  let request =
    ControlRequest { id: "r1".into(), command: ControlCommand::VerifyEpoch { repo: repo(), task: task(), epoch: 7 } };
  let response = ControlClient::new(path.clone()).send(&request).expect("answered");
  assert_eq!(response.outcome, Ok(json!({"verified": true})));
  serving.join().expect("server").remove().expect("cleanup");
  assert!(!path.as_path().exists(), "the socket file is removed on shutdown");
}

#[test]
fn a_stale_socket_is_replaced_but_a_live_one_is_not() {
  let dir = short_dir();
  let path = socket_in(&dir);
  let live = ControlSocketServer::bind(&path).expect("bind");
  assert_eq!(ControlSocketServer::bind(&path).map(|_| ()).map_err(|e| e.kind()), Err(std::io::ErrorKind::AddrInUse));
  drop(live);
  assert!(path.as_path().exists(), "dropping the listener leaves the file behind");
  ControlSocketServer::bind(&path).expect("a socket nobody answers is replaced");
}

#[test]
fn a_world_readable_work_dir_is_refused() {
  let dir = short_dir();
  let path = socket_in(&dir);
  std::fs::create_dir(path.dir()).expect("dir");
  std::fs::set_permissions(path.dir(), std::fs::Permissions::from_mode(0o755)).expect("chmod");
  assert_eq!(
    ControlSocketServer::bind(&path).map(|_| ()).map_err(|e| e.kind()),
    Err(std::io::ErrorKind::PermissionDenied)
  );
}

/// REV46-017：置き場がシンボリックリンクなら、リンク先が 0700 のディレクトリでも拒否する。ロックのファイルも
/// 作らない（置き場の検査はロックの取得より前）。
#[test]
fn a_symlinked_work_dir_is_refused_before_the_lock_is_created() {
  let dir = short_dir();
  let target = dir.path().join("real");
  std::fs::create_dir(&target).expect("dir");
  std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700)).expect("chmod");
  let path = socket_in(&dir);
  std::os::unix::fs::symlink(&target, path.dir()).expect("symlink");
  assert_eq!(InstanceLock::acquire(&path).map(|_| ()).map_err(|e| e.kind()), Err(std::io::ErrorKind::PermissionDenied));
  assert!(!target.join("worksteal.lock").exists(), "no lock file is created through the link");
  assert_eq!(
    ControlSocketServer::bind(&path).map(|_| ()).map_err(|e| e.kind()),
    Err(std::io::ErrorKind::PermissionDenied)
  );
  let world_readable = short_dir();
  let open = socket_in(&world_readable);
  std::fs::create_dir(open.dir()).expect("dir");
  std::fs::set_permissions(open.dir(), std::fs::Permissions::from_mode(0o755)).expect("chmod");
  assert!(InstanceLock::acquire(&open).is_err());
  assert!(!open.lock_path().exists(), "the permission check runs before the lock file is created");
}

/// REV46-017：ソケットの場所にソケット以外のファイルがあれば消さずに拒否する（古いソケットだけを置き換える）。
#[test]
fn a_non_socket_file_at_the_socket_path_is_never_removed() {
  let dir = short_dir();
  let path = socket_in(&dir);
  drop(InstanceLock::acquire(&path).expect("lock prepares the private dir"));
  std::fs::write(path.as_path(), b"not a socket").expect("file");
  assert_eq!(
    ControlSocketServer::bind(&path).map(|_| ()).map_err(|e| e.kind()),
    Err(std::io::ErrorKind::AlreadyExists)
  );
  assert_eq!(std::fs::read(path.as_path()).expect("kept"), b"not a socket");
}

fn fake_server(path: &SocketPath, reply: Option<&'static str>) -> thread::JoinHandle<()> {
  std::fs::create_dir_all(path.dir()).expect("dir");
  let listener = UnixListener::bind(path.as_path()).expect("bind");
  thread::spawn(move || {
    let (mut stream, _) = listener.accept().expect("accept");
    let mut byte = [0u8; 1];
    while stream.read(&mut byte).map(|n| n == 1 && byte[0] != b'\n').unwrap_or(false) {}
    match reply {
      | Some(line) => stream.write_all(line.as_bytes()).expect("reply"),
      | None => thread::sleep(Duration::from_millis(800)),
    }
  })
}

fn verify() -> ControlRequest {
  ControlRequest { id: "r1".into(), command: ControlCommand::VerifyEpoch { repo: repo(), task: task(), epoch: 1 } }
}

/// §4.3：デーモン不在・応答しない偽サーバ・`v:2` を返す偽サーバは、どれも終了コード 3 の安全側の拒否になる。
#[test]
fn absent_silent_and_mismatched_daemons_are_refused_with_exit_code_3() {
  let dir = short_dir();
  let path = socket_in(&dir);
  let absent = ControlClient::new(path.clone()).send(&verify());
  assert_eq!(absent, Err(ControlClientError::Unreachable));

  let silent = fake_server(&path, None);
  let timed_out = ControlClient::new(path.clone()).with_reply_within(Duration::from_millis(200)).send(&verify());
  assert_eq!(timed_out, Err(ControlClientError::Timeout));
  silent.join().expect("silent");
  std::fs::remove_file(path.as_path()).expect("rm");

  let newer = fake_server(&path, Some("{\"v\":2,\"id\":\"r1\",\"ok\":true,\"result\":{\"verified\":true}}\n"));
  assert_eq!(ControlClient::new(path.clone()).send(&verify()), Err(ControlClientError::VersionMismatch));
  newer.join().expect("newer");
  std::fs::remove_file(path.as_path()).expect("rm");

  let garbage = fake_server(&path, Some("not json\n"));
  assert_eq!(ControlClient::new(path.clone()).send(&verify()), Err(ControlClientError::Malformed));
  garbage.join().expect("garbage");
  for error in [ControlClientError::Unreachable, ControlClientError::Timeout, ControlClientError::VersionMismatch] {
    assert_eq!(error.exit_code(), 3);
  }
}

#[test]
fn an_oversized_line_gets_malformed_request() {
  let dir = short_dir();
  let path = socket_in(&dir);
  let server = ControlSocketServer::bind(&path).expect("bind");
  let serving = thread::spawn(move || {
    server.serve_one(|decoded| {
      let (id, code) = decoded.expect_err("too large");
      ControlResponse::error(id, code)
    })
  });
  let mut stream = UnixStream::connect(path.as_path()).expect("connect");
  stream.write_all(&vec![b'x'; worksteal_runtime::ControlFrame::MAX_BYTES]).expect("exactly the limit, no newline");
  let mut answer = String::new();
  stream.read_to_string(&mut answer).expect("answer");
  assert!(answer.contains("MalformedRequest"), "{answer}");
  serving.join().expect("join").expect("serve");
}

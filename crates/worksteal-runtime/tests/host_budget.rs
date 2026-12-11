//! `HostBudgetMonitor` を偽の `sysctl`・`heavy-queue` と実 `lsof` で確かめる。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use tempfile::TempDir;
use worksteal_runtime::{
  AbsoluteProgram, EnvVarName, HostBudgetMonitor, HostBudgetPort, WorktreeActivity, WorktreePath,
};

const LEAN_TICKET: &str = r#"{"pid":1,"worktree":"@WT@","enqueued":1.0,"exclusive":false,"requested":null,"repo":"o/r","priority":null,"ages":true,"decider":true,"confirms":true,"kind":"lean"}"#;

struct Host {
  _dir: TempDir,
  root: PathBuf,
}

impl Host {
  fn new() -> Self {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(dir.path()).expect("canonical");
    fs::create_dir(root.join("queue")).expect("queue");
    fs::create_dir(root.join("wt")).expect("worktree");
    Self { _dir: dir, root }
  }

  fn script(&self, name: &str, body: &str) -> AbsoluteProgram {
    let path = self.root.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    AbsoluteProgram::new(&path).expect("absolute")
  }

  fn monitor(&self, sysctl_body: &str, lsof: &str) -> HostBudgetMonitor {
    let env = vec![(EnvVarName::parse("PATH").expect("name"), "/usr/bin:/bin".to_string())];
    let lsof =
      if lsof == REAL_LSOF { lsof_program() } else { AbsoluteProgram::new(Path::new(lsof)).expect("absolute") };
    HostBudgetMonitor::new(self.script("sysctl", sysctl_body), lsof, env)
  }

  fn with_queue(&self, monitor: HostBudgetMonitor, status_body: &str, queue: &Path) -> HostBudgetMonitor {
    monitor.with_heavy_queue(self.script("heavy-queue", status_body), queue.to_path_buf(), Duration::from_secs(5))
  }

  fn ticket(&self, name: &str, worktree: &Path, started: bool) {
    let body = LEAN_TICKET.replace("@WT@", &worktree.display().to_string());
    fs::write(self.root.join("queue").join(name), body).expect("ticket");
    if started {
      fs::write(self.root.join("queue").join(format!("{name}.started")), "").expect("started");
    }
  }
}

const REAL_LSOF: &str = "lsof";

/// macOS は `/usr/sbin`、CI の Linux は `/usr/bin` に置かれるので、検索パスから引く。
fn lsof_program() -> AbsoluteProgram {
  let mut search = std::env::var_os("PATH").unwrap_or_default();
  search.push(":/usr/sbin:/usr/bin:/sbin");
  AbsoluteProgram::resolve("lsof", &search).expect("lsof is required for the probe checks")
}

const SYSCTL_OK: &str = "printf '87602\\n491520\\n'";
const STATUS_OK: &str =
  "printf 'heavy-queue の同時実行の上限: 4\\n実行中: pid 1 /w [種類 apalache]（1 に並び、2 から実行）\\n'";

#[test]
fn samples_kern_num_files_and_running_tickets() {
  let host = Host::new();
  host.ticket("01-1.ticket", Path::new("/w/a"), true);
  host.ticket("02-2.ticket", Path::new("/w/b"), false);
  let mut monitor = host.with_queue(host.monitor(SYSCTL_OK, REAL_LSOF), "exit 1", &host.root.join("queue"));
  let sample = monitor.sample_budget().expect("sample");
  assert_eq!(sample.kern_num_files_ratio.get(), 179);
  assert_eq!((sample.active_lean_builds, sample.active_apalache_runs), (1, 0));
}

#[test]
fn falls_back_to_status_text_and_fails_when_both_sources_fail() {
  let host = Host::new();
  let missing = host.root.join("no-such-queue");
  let mut fallback = host.with_queue(host.monitor(SYSCTL_OK, REAL_LSOF), STATUS_OK, &missing);
  let sample = fallback.sample_budget().expect("fallback");
  assert_eq!((sample.active_lean_builds, sample.active_apalache_runs), (0, 1));

  let mut neither = host.with_queue(host.monitor(SYSCTL_OK, REAL_LSOF), "echo broken; exit 1", &missing);
  assert!(neither.sample_budget().is_err());
}

#[test]
fn disabled_heavy_queue_reads_nothing_and_reports_zero() {
  let host = Host::new();
  let mut monitor = host.monitor(SYSCTL_OK, REAL_LSOF);
  let sample = monitor.sample_budget().expect("sample");
  assert_eq!((sample.active_lean_builds, sample.active_apalache_runs), (0, 0));
}

#[test]
fn any_sysctl_failure_fails_the_sample() {
  let host = Host::new();
  for body in [
    "printf '87602\\n491520\\n'; echo 'sysctl: unknown oid' >&2; exit 1",
    "printf '87602\\n'",
    "printf '600000\\n491520\\n'",
    "sleep 30",
  ] {
    let mut monitor = host.monitor(body, REAL_LSOF);
    assert!(monitor.sample_budget().is_err(), "{body}");
  }
}

#[test]
fn probe_activity_sees_worktree_processes_and_tickets() {
  let host = Host::new();
  let worktree = WorktreePath::parse(&host.root.join("wt")).expect("absolute");
  let queue = host.root.join("queue");
  let mut monitor = host.with_queue(host.monitor(SYSCTL_OK, REAL_LSOF), "exit 1", &queue);
  let idle = monitor.probe_activity(&worktree).expect("probe");
  assert!(!idle.has_worktree_process && !idle.has_heavy_queue_job);

  let mut sleeper = Command::new("/bin/sleep").arg("60").current_dir(worktree.as_path()).spawn().expect("sleep");
  let busy = monitor.probe_activity(&worktree);
  sleeper.kill().expect("kill");
  sleeper.wait().expect("reap");
  assert!(busy.expect("probe").has_worktree_process);

  host.ticket("04-4.ticket", &host.root.join("wt-extra"), true);
  assert!(!monitor.probe_activity(&worktree).expect("probe").has_heavy_queue_job, "a sibling prefix is not inside");
  host.ticket("03-3.ticket", &worktree.as_path().join("sub"), false);
  assert!(monitor.probe_activity(&worktree).expect("probe").has_heavy_queue_job);
}

/// REV46-016：`lsof` が実行できなければ「プロセスなし」に倒さず失敗として返す（デーモンは
/// `worksteal_host_sample_failures_total{source="lsof"}` を数え、既定値で続ける）。
/// PRRT_kwDOWNkIuc7C_yjg：`lsof` が失敗しても、別に読める heavy-queue の札の有無は捨てない。
#[test]
fn a_failing_lsof_is_reported_as_a_failure_and_keeps_the_queue_activity() {
  let host = Host::new();
  let worktree = WorktreePath::parse(&host.root.join("wt")).expect("absolute");
  let queue = host.root.join("queue");
  host.ticket("05-5.ticket", &worktree.as_path().join("sub"), true);
  let mut sleeper = Command::new("/bin/sleep").arg("60").current_dir(worktree.as_path()).spawn().expect("sleep");
  let mut monitor = host.with_queue(host.monitor(SYSCTL_OK, "/nonexistent/lsof"), "exit 1", &queue);
  let activity = monitor.probe_activity(&worktree);
  let many = monitor.probe_activities(std::slice::from_ref(&worktree));
  sleeper.kill().expect("kill");
  sleeper.wait().expect("reap");
  assert_eq!(activity.map_err(|e| e.kind()), Err(worksteal_runtime::PortErrorKind::Unavailable));
  assert_eq!(many.process_scan_failure.map(|e| e.kind()), Some(worksteal_runtime::PortErrorKind::Unavailable));
  let expected = WorktreeActivity { has_worktree_process: false, has_heavy_queue_job: true };
  assert_eq!(many.activities, vec![expected], "the queue ticket survives the lsof failure");
}

/// REV31-006：作業ツリーがいくつあっても `lsof` は 1 回だけ実行し、その出力を全作業ツリーへ分ける。
#[test]
fn probe_activities_runs_lsof_once_for_every_worktree() {
  let host = Host::new();
  let trees: Vec<PathBuf> = ["wt", "wt2", "wt3"].iter().map(|name| host.root.join(name)).collect();
  for tree in trees.iter().skip(1) {
    fs::create_dir(tree).expect("worktree");
  }
  let count = host.root.join("lsof-count");
  let body = format!(
    "echo run >> '{}'\nprintf 'p1\\nfcwd\\nn{}/src\\np2\\nfcwd\\nn{}\\n'",
    count.display(),
    trees[0].display(),
    trees[2].display()
  );
  let lsof = host.script("lsof", &body);
  let env = vec![(EnvVarName::parse("PATH").expect("name"), "/usr/bin:/bin".to_string())];
  let mut monitor = HostBudgetMonitor::new(host.script("sysctl", SYSCTL_OK), lsof, env);
  let worktrees: Vec<WorktreePath> = trees.iter().map(|tree| WorktreePath::parse(tree).expect("absolute")).collect();
  let probe = monitor.probe_activities(&worktrees);
  assert!(probe.process_scan_failure.is_none());
  let activities = probe.activities;
  let busy: Vec<bool> = activities.iter().map(|a| a.has_worktree_process).collect();
  assert_eq!(busy, vec![true, false, true]);
  assert_eq!(fs::read_to_string(&count).expect("count").lines().count(), 1, "one lsof run per tick");
}

/// PRRT_kwDOWNkIuc7DBb0Z：`lsof` が終わっても走査が不完全（終了コード 1 で見つからなかった作業ツリー・
/// 空の出力で終了コード 2）なら、その失敗を `process_scan_failure` に返す。見つかったプロセスと札は捨てない。
#[test]
fn an_incomplete_lsof_scan_is_reported_and_keeps_what_it_found() {
  let host = Host::new();
  let trees = [host.root.join("wt"), host.root.join("wt2")];
  fs::create_dir(&trees[1]).expect("worktree");
  let worktrees: Vec<WorktreePath> = trees.iter().map(|tree| WorktreePath::parse(tree).expect("absolute")).collect();
  host.ticket("06-6.ticket", &trees[1].join("sub"), true);
  let queue = host.root.join("queue");
  let partial = host.script("lsof", &format!("printf 'p1\\nfcwd\\nn{}\\n'\nexit 1", trees[0].display()));
  let env = vec![(EnvVarName::parse("PATH").expect("name"), "/usr/bin:/bin".to_string())];
  let mut monitor =
    host.with_queue(HostBudgetMonitor::new(host.script("sysctl", SYSCTL_OK), partial, env.clone()), "exit 1", &queue);
  let probe = monitor.probe_activities(&worktrees);
  assert_eq!(probe.process_scan_failure.map(|e| e.kind()), Some(worksteal_runtime::PortErrorKind::Unavailable));
  let found = WorktreeActivity { has_worktree_process: true, has_heavy_queue_job: false };
  let unknown = WorktreeActivity { has_worktree_process: false, has_heavy_queue_job: true };
  assert_eq!(probe.activities, vec![found, unknown]);

  let empty = host.script("lsof-empty", "exit 2");
  let mut monitor =
    host.with_queue(HostBudgetMonitor::new(host.script("sysctl", SYSCTL_OK), empty, env), "exit 1", &queue);
  let probe = monitor.probe_activities(std::slice::from_ref(&worktrees[1]));
  assert_eq!(probe.process_scan_failure.map(|e| e.kind()), Some(worksteal_runtime::PortErrorKind::Unavailable));
  assert_eq!(probe.activities, vec![unknown], "the queue ticket survives the incomplete scan");
  let single = monitor.probe_activity(&worktrees[1]).map_err(|e| e.kind());
  assert_eq!(single, Err(worksteal_runtime::PortErrorKind::Unavailable));
}

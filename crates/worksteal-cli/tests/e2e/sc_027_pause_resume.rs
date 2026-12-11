//! SC-027：実バイナリの `pause`・`resume`（リポジトリ単位と全体）で割当が止まり、再開する。`status --json` と
//! デーモンを止めた後の `status --offline` が同じ状態を示す。

use std::time::Duration;

use crate::support::{
  ConfigSpec, Daemon, REPO, Scratch, code, fake_commands, run, stderr, stdout, wait_for, worksteal, write_config,
};

fn status(dir: &Scratch, socket: &str) -> String {
  let output = run(dir, &["status", "--socket", socket, "--json"]);
  assert_eq!(code(&output), 0, "{}", stderr(&output));
  stdout(&output)
}

#[test]
fn sc_027_pause_and_resume_gate_assignment_per_repository_and_globally() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let (bin, _log) = fake_commands(&dir);
  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), false);
  let socket = daemon.socket_arg();
  let ok = |args: &[&str]| {
    let output = run(&dir, &[args, &["--socket", &socket]].concat());
    assert_eq!(code(&output), 0, "{args:?}: {}", stderr(&output));
    stdout(&output)
  };

  assert!(ok(&["pause", "--repo", REPO]).contains("\"scope\":\"acme/alpha\""));
  assert!(status(&dir, &socket).contains("\"paused\":true"));
  assert!(ok(&["enqueue", "--repo", REPO, "--issues", "31"]).contains("\"task\":"));
  std::thread::sleep(Duration::from_secs(3));
  let paused = status(&dir, &socket);
  assert!(paused.contains("\"Queued\":1") && paused.contains("\"Assigned\":0"), "{paused}");

  assert!(ok(&["pause"]).contains("\"scope\":\"global\""));
  assert!(ok(&["resume", "--repo", REPO]).contains("\"scope\":\"acme/alpha\""));
  std::thread::sleep(Duration::from_secs(3));
  let global = status(&dir, &socket);
  assert!(global.contains("\"global_paused\":true") && global.contains("\"Queued\":1"), "{global}");

  assert!(ok(&["resume"]).contains("\"scope\":\"global\""));
  assert!(status(&dir, &socket).contains("\"global_paused\":false"));
  // 割当にはホスト資源の標本（macOS の `sysctl kern.num_files`）が要る。ほかの OS では標本が取れず、核は安全側の
  // 上限値で割当を止めたままなので、再開後の割当は macOS でだけ確かめる。
  if cfg!(target_os = "macos") {
    let assigned = wait_for(Duration::from_secs(15), || !status(&dir, &socket).contains("\"Queued\":1"));
    assert!(assigned, "the task leaves the queue once both pauses are lifted: {}", status(&dir, &socket));
  }
  assert!(ok(&["pause"]).contains("\"scope\":\"global\""));
  let text = run(&dir, &["status", "--socket", &socket]);
  assert!(stdout(&text).starts_with("global_paused=true "), "{}", stdout(&text));
  assert_eq!(daemon.stop(), 0);

  let config = config.display().to_string();
  let offline = run(&dir, &["status", "--offline", "--config", &config, "--json"]);
  assert_eq!(code(&offline), 0, "{}", stderr(&offline));
  assert!(stdout(&offline).contains("\"global_paused\":true"), "{}", stdout(&offline));
  assert!(stdout(&offline).contains("\"paused\":false"), "{}", stdout(&offline));
  let unknown = run(&dir, &["status", "--offline", "--config", &config, "--repo", "acme/none"]);
  assert_eq!(code(&unknown), 1, "an unknown repository is a domain rejection");
  let mixed = run(&dir, &["status", "--offline", "--socket", "/tmp/x.sock", "--config", &config]);
  assert_eq!(code(&mixed), 64);
}

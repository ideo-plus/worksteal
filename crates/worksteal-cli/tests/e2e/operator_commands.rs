//! REV47-006：実バイナリでの網羅の穴を埋める。`doctor` の正常系の 0、`validate-config --production` の有無の差、
//! 本番のデーモンでの `report-status --request-action`・`recover-task`・`exclude`・`unexclude`（CLI → ソケット →
//! 核）、`verify-epoch` が `ok:true` でも `verified` が `true` でなければ 1。

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::thread;
use std::time::Duration;

use worksteal_runtime::HostBudgetMonitor;

use crate::support::{
  ConfigSpec, Daemon, REPO, Scratch, accept_within, code, fake_command, fake_commands, run, seed_leased_tasks, stderr,
  stdout, worksteal, write_config,
};

#[test]
fn doctor_exits_0_when_every_prerequisite_holds() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let (bin, log) = fake_commands(&dir);
  fake_command(&bin, &log, "lsof", "exit 0");
  let doctor = worksteal(&dir, Some(&bin), &[])
    .args(["doctor", "--config", &config.display().to_string()])
    .output()
    .expect("doctor");
  assert_eq!(code(&doctor), 0, "{}", stdout(&doctor));
  let report = stdout(&doctor);
  assert!(!report.contains("fail "), "{report}");
  for line in ["ok   config: valid", "ok   orca:run_current:", "ok   orca:worker_start:", "ok   lsof:"] {
    assert!(report.contains(line), "{line} in {report}");
  }
  // macOS の固定の場所に `lsof` が無い環境（Linux）では、検索パスの偽物が実際に呼ばれる（RR47-001）。
  if !Path::new(HostBudgetMonitor::LSOF_PATH).exists() {
    assert!(log.join("lsof.args").exists(), "the fake lsof on the search path was used");
  }
}

#[test]
fn validate_config_checks_the_production_prerequisites_only_with_the_flag() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: false, extra: "", repo_extra: "" });
  let config = config.display().to_string();
  let plain = run(&dir, &["validate-config", "--config", &config]);
  assert_eq!(code(&plain), 0, "{}", stderr(&plain));
  let production = run(&dir, &["validate-config", "--config", &config, "--production", "--json"]);
  assert_eq!(code(&production), 2);
  assert!(stdout(&production).contains("\"path\":\"orca.caller_handle\""), "{}", stdout(&production));
  let ready = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let ready = run(&dir, &["validate-config", "--config", &ready.display().to_string(), "--production"]);
  assert_eq!(code(&ready), 0, "{}", stderr(&ready));
}

#[test]
fn restricted_requests_recovery_and_exclusion_reach_the_core_of_a_production_daemon() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let seeded = seed_leased_tasks(&config, &[61, 62]);
  let [(escalating, epoch), (excluded, _)] = seeded.as_slice() else { panic!("two leased tasks") };
  let (escalating, epoch, excluded) = (escalating.as_str(), epoch.get().to_string(), excluded.as_str());
  let (bin, _log) = fake_commands(&dir);
  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), false);
  let socket = daemon.socket_arg();
  let cli = |args: &[&str]| run(&dir, &[args, &["--socket", &socket, "--repo", REPO]].concat());
  let status = || stdout(&run(&dir, &["status", "--socket", &socket, "--json"]));

  let premature = cli(&["recover-task", "--task", escalating]);
  assert_eq!(code(&premature), 1, "an assigned task is not escalated yet: {}", stderr(&premature));
  let request = cli(&["report-status", "--task", escalating, "--epoch", &epoch, "--request-action", "force-push"]);
  assert_eq!(code(&request), 0, "{}", stderr(&request));
  assert!(status().contains("\"Escalated\":1"), "{}", status());
  let recovered = cli(&["recover-task", "--task", escalating]);
  assert_eq!(code(&recovered), 0, "{}", stderr(&recovered));
  assert!(status().contains("\"Escalated\":0"), "{}", status());

  assert_eq!(code(&cli(&["exclude", "--task", excluded])), 0);
  let unexcluded = cli(&["unexclude", "--task", excluded]);
  assert_eq!(code(&unexcluded), 0, "{}", stderr(&unexcluded));
  let unknown = cli(&["unexclude", "--task", "01ARZ3NDEKTSV4RRFFQ69G5FAV"]);
  assert_eq!(code(&unknown), 1, "an unknown task is a domain rejection: {}", stderr(&unknown));
  assert_eq!(daemon.stop(), 0);
}

/// `v:1` で `ok:true` を返す偽サーバ。`result` を `results` の順に 1 接続ずつ返し、件数を返し終えたら抜ける
/// （接続の待ちは 30 秒、読み取りは 10 秒の期限）。
fn serve(socket: &std::path::Path, results: &'static [&'static str]) -> thread::JoinHandle<()> {
  let listener = UnixListener::bind(socket).expect("bind");
  thread::spawn(move || {
    for result in results {
      let mut stream = accept_within(&listener, Duration::from_secs(30));
      let mut line = String::new();
      let _ = BufReader::new(&stream).read_line(&mut line);
      let id = line.split("\"id\":\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or("").to_string();
      let _ = stream.write_all(format!("{{\"v\":1,\"id\":\"{id}\",\"ok\":true,\"result\":{result}}}\n").as_bytes());
    }
  })
}

#[test]
fn verify_epoch_exits_1_unless_the_answer_says_verified_true() {
  let dir = Scratch::new();
  let socket = dir.join("v1.sock");
  let server = serve(&socket, &[r#"{"verified":false}"#, "{}", r#"{"verified":"true"}"#, r#"{"verified":true}"#]);
  let socket = socket.display().to_string();
  let args =
    ["verify-epoch", "--socket", &socket, "--repo", REPO, "--task", "01ARZ3NDEKTSV4RRFFQ69G5FAV", "--epoch", "3"];
  for label in ["verified false", "verified missing", "verified not a boolean"] {
    let output = run(&dir, &args);
    assert_eq!(code(&output), 1, "{label}: {}", stderr(&output));
    assert!(stderr(&output).contains("the epoch was not verified"), "{label}");
  }
  let verified = run(&dir, &args);
  assert_eq!(code(&verified), 0, "the positive control: {}", stderr(&verified));
  server.join().expect("server");
}

#[test]
fn doctor_rejects_a_symlink_to_a_private_work_dir() {
  use std::os::unix::fs::PermissionsExt;
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let private = dir.join("private");
  std::fs::create_dir(&private).expect("private");
  std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).expect("mode");
  std::os::unix::fs::symlink(private, dir.join("w")).expect("symlink");
  let (bin, _) = fake_commands(&dir);
  let result = worksteal(&dir, Some(&bin), &[])
    .args(["doctor", "--config", config.to_str().expect("config")])
    .output()
    .expect("doctor");
  assert_eq!(code(&result), 3);
  assert!(stdout(&result).contains("fail work_dir:"), "{}", stdout(&result));
}

#[test]
fn invalid_address_diagnostics_keep_the_field_and_omit_the_rejected_value() {
  let dir = Scratch::new();
  let config = write_config(
    &dir,
    &ConfigSpec {
      production: false,
      extra: "webhook:\n  enabled: false\n  bind_addr: VALUE_SENTINEL\n",
      repo_extra: "",
    },
  );
  for json in [false, true] {
    let mut args = vec!["validate-config", "--config", config.to_str().expect("config")];
    if json {
      args.push("--json");
    }
    let result = run(&dir, &args);
    assert_eq!(code(&result), 2);
    let diagnostic = format!("{}{}", stdout(&result), stderr(&result));
    assert!(diagnostic.contains("webhook.bind_addr") && !diagnostic.contains("VALUE_SENTINEL"), "{diagnostic}");
  }
}

#[test]
fn doctor_resolves_the_configured_heavy_queue_executable() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let yaml = std::fs::read_to_string(&config)
    .unwrap()
    .replace("  heavy_queue:\n    enabled: false", "  heavy_queue:\n    enabled: true\n    binary_path: hq");
  std::fs::write(&config, yaml).unwrap();
  let (bin, log) = fake_commands(&dir);
  std::fs::rename(bin.join("heavy-queue"), bin.join("hq")).unwrap();
  fake_command(&bin, &log, "lsof", "exit 0");
  let doctor =
    worksteal(&dir, Some(&bin), &[]).args(["doctor", "--config", config.to_str().unwrap()]).output().unwrap();
  assert_eq!(code(&doctor), 0, "{}", stdout(&doctor));
}
#[test]
fn doctor_requires_path_to_be_a_worktree_option_value() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let (bin, log) = crate::support::fake_commands_with_orca(
    &dir,
    "*'worker-start --help'*) echo 'Usage: --from <handle> --worktree none --output path:<path>'; exit 0 ;;",
  );
  fake_command(&bin, &log, "lsof", "exit 0");
  let doctor =
    worksteal(&dir, Some(&bin), &[]).args(["doctor", "--config", config.to_str().unwrap()]).output().unwrap();
  assert_eq!(code(&doctor), 3, "{}", stdout(&doctor));
  assert!(stdout(&doctor).contains("fail orca:worker_start"));
}

#[test]
fn version_flags_print_package_version_and_build_commit_and_exit_0() {
  let dir = Scratch::new();
  let commit = option_env!("WORKSTEAL_BUILD_COMMIT");
  assert!(commit.is_some(), "a build inside the git checkout embeds the commit");
  let expected = format!("worksteal {} ({})\n", env!("CARGO_PKG_VERSION"), commit.unwrap_or_default());
  for flag in ["--version", "-V"] {
    let output = run(&dir, &[flag]);
    assert_eq!(code(&output), 0, "{flag}: {}", stderr(&output));
    assert_eq!(stdout(&output), expected, "{flag}");
    assert!(stderr(&output).is_empty(), "{flag}: {}", stderr(&output));
  }
}

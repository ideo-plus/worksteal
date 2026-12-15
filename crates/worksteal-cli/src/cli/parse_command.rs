//! 先頭の位置引数でサブコマンドを選び、そのファイルの解析へ渡す。

use std::ffi::OsString;

use lexopt::{Arg, Parser};

use super::parse_acknowledge_orca_run::parse_acknowledge_orca_run;
use super::parse_complete_task::parse_complete_task;
use super::parse_confirm_not_started::parse_confirm_not_started;
use super::parse_daemon::parse_daemon;
use super::parse_doctor::parse_doctor;
use super::parse_enqueue::parse_enqueue;
use super::parse_events::parse_events;
use super::parse_exclude::parse_exclude;
use super::parse_launchd_plist::parse_launchd_plist;
use super::parse_pause::parse_pause;
use super::parse_recover_task::parse_recover_task;
use super::parse_reload::parse_reload;
use super::parse_report_complete::parse_report_complete;
use super::parse_report_status::parse_report_status;
use super::parse_reprioritize::parse_reprioritize;
use super::parse_resume::parse_resume;
use super::parse_status::parse_status;
use super::parse_unexclude::parse_unexclude;
use super::parse_validate_config::parse_validate_config;
use super::parse_verify_epoch::parse_verify_epoch;
use super::{CliCommand, UsageError};

type SubcommandParser = fn(&mut Parser) -> Result<CliCommand, UsageError>;

const SUBCOMMANDS: [(&str, SubcommandParser); 20] = [
  ("daemon", parse_daemon),
  ("enqueue", parse_enqueue),
  ("exclude", parse_exclude),
  ("unexclude", parse_unexclude),
  ("reprioritize", parse_reprioritize),
  ("complete-task", parse_complete_task),
  ("recover-task", parse_recover_task),
  ("pause", parse_pause),
  ("resume", parse_resume),
  ("reload", parse_reload),
  ("status", parse_status),
  ("verify-epoch", parse_verify_epoch),
  ("report-complete", parse_report_complete),
  ("report-status", parse_report_status),
  ("validate-config", parse_validate_config),
  ("doctor", parse_doctor),
  ("launchd-plist", parse_launchd_plist),
  ("acknowledge-orca-run", parse_acknowledge_orca_run),
  ("confirm-not-started", parse_confirm_not_started),
  ("events", parse_events),
];

/// 引数（プログラム名を除く）を解析する。
pub fn parse_command<I: IntoIterator<Item = OsString>>(args: I) -> Result<CliCommand, UsageError> {
  let mut parser = Parser::from_args(args);
  let name = match parser.next()? {
    | Some(Arg::Value(name)) => name,
    | Some(Arg::Short('h') | Arg::Long("help")) => return Ok(CliCommand::Help),
    | Some(Arg::Short('V') | Arg::Long("version")) => return Ok(CliCommand::Version),
    | Some(_) => return Err(UsageError::new("unknown option")),
    | None => return Err(UsageError::new("a subcommand is required")),
  };
  let parse = SUBCOMMANDS
    .iter()
    .find(|(known, _)| name.to_str() == Some(*known))
    .map(|(_, parse)| *parse)
    .ok_or(UsageError::new("unknown subcommand"))?;
  parse(&mut parser)
}

#[cfg(test)]
mod tests {
  use std::ffi::OsString;

  use std::path::PathBuf;

  use worksteal_domain::{IssueNumber, PrNumber, PriorityTier, RestrictedAction};
  use worksteal_runtime::{ControlCommand, DaemonEffects, RepoId, TaskUlid};

  use super::{SUBCOMMANDS, parse_command};
  use crate::{CliCommand, ControlTarget};

  const TASK: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

  fn repo() -> RepoId {
    RepoId::parse("o/r").expect("repo")
  }

  fn task() -> TaskUlid {
    TaskUlid::parse(TASK).expect("task")
  }

  fn issue(n: u64) -> IssueNumber {
    IssueNumber::new(n).expect("issue")
  }

  fn control(args: &[&str]) -> (ControlTarget, ControlCommand) {
    match parse(args) {
      | Ok(CliCommand::Control { target, command }) => (target, command),
      | other => panic!("{args:?}: {other:?}"),
    }
  }

  #[test]
  fn socket_commands_parse_into_typed_requests() {
    let socket = ControlTarget { socket: Some(PathBuf::from("/s.sock")), config: None, effects: None };
    let (target, command) = control(&[
      "enqueue",
      "--socket",
      "/s.sock",
      "--repo",
      "o/r",
      "--issues",
      "3,1,2",
      "--parent-issue",
      "9",
      "--priority",
      "bug-first",
    ]);
    assert_eq!(target, socket);
    let issues = vec![issue(3), issue(1), issue(2)];
    let expected =
      ControlCommand::Enqueue { repo: repo(), issues, parent_issue: Some(issue(9)), priority: PriorityTier::BugFirst };
    assert_eq!(command, expected);
    let (_, command) = control(&["enqueue", "--config", "/c.yaml", "--repo", "o/r", "--issues", "4"]);
    let expected = ControlCommand::Enqueue {
      repo: repo(),
      issues: vec![issue(4)],
      parent_issue: None,
      priority: PriorityTier::Normal,
    };
    assert_eq!(command, expected);
    let (_, command) = control(&[
      "report-status",
      "--repo",
      "o/r",
      "--task",
      TASK,
      "--epoch",
      "7",
      "--pr",
      "12",
      "--request-action",
      "force-push",
    ]);
    let expected = ControlCommand::ReportStatus {
      repo: repo(),
      task: task(),
      epoch: 7,
      pr: Some(PrNumber::new(12).expect("pr")),
      request_action: Some(RestrictedAction::ForcePush),
    };
    assert_eq!(command, expected);
    assert_eq!(
      control(&["verify-epoch", "--repo", "o/r", "--task", TASK, "--epoch", "1"]).1,
      ControlCommand::VerifyEpoch { repo: repo(), task: task(), epoch: 1 }
    );
    assert_eq!(control(&["pause", "--repo", "o/r"]).1, ControlCommand::Pause { repo: Some(repo()) });
    assert_eq!(control(&["resume"]).1, ControlCommand::Resume { repo: None });
    assert_eq!(control(&["reload"]).1, ControlCommand::Reload);
  }

  #[test]
  fn values_out_of_range_are_usage_errors() {
    let base = ["verify-epoch", "--repo", "o/r", "--task", TASK, "--epoch"];
    assert!(parse(&[&base[..], &["0"]].concat()).is_err());
    assert!(parse(&[&base[..], &["x"]].concat()).is_err());
    let issues = |list: &str| parse(&["enqueue", "--repo", "o/r", "--issues", list]);
    let fifty = (1..=50).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let fifty_one = (1..=51).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    assert!(issues(&fifty).is_ok());
    assert!(issues(&fifty_one).is_err());
    for bad in ["", "1,1", "1,,2", "0", "-1"] {
      assert!(issues(bad).is_err(), "{bad:?}");
    }
    assert!(parse(&["enqueue", "--repo", "o/r", "--issues", "1", "--parent-issue", "0"]).is_err());
    assert!(parse(&["report-status", "--repo", "o/r", "--task", TASK, "--epoch", "1", "--pr", "0"]).is_err());
    assert!(parse(&["exclude", "--repo", "bad", "--task", TASK]).is_err());
    assert!(parse(&["pause", "--repo", "bad"]).is_err());
    assert!(parse(&["exclude", "--repo", "o/r", "--task", "short"]).is_err());
    assert!(parse(&["daemon", "--config", ""]).is_err());
    assert!(parse(&["status", "--offline"]).is_err());
    let plist =
      |extra: &[&str]| parse(&[&["launchd-plist", "--config", "/c.yaml", "--binary", "/b"][..], extra].concat());
    assert!(plist(&[]).is_err(), "--path is required");
    assert!(plist(&["--path", ""]).is_err());
    assert!(plist(&["--path", "/usr/bin\n/evil"]).is_err());
    assert!(plist(&["--path", "/usr/bin\u{1}"]).is_err());
    assert!(parse(&["launchd-plist", "--config", "/c\n.yaml", "--binary", "/b", "--path", "/p"]).is_err());
    assert!(parse(&["launchd-plist", "--config", "/c.yaml", "--binary", "/b\u{7f}", "--path", "/p"]).is_err());
    assert!(parse(&["acknowledge-orca-run"]).is_err(), "--config is required");
    assert!(parse(&["acknowledge-orca-run", "--config", "/a", "--config", "/b"]).is_err());
  }

  #[test]
  fn local_commands_keep_their_paths_and_flags() {
    assert_eq!(
      parse(&["events", "--config", "/c.yaml"]),
      Ok(CliCommand::Events { config: PathBuf::from("/c.yaml"), since: None, limit: 100, json: false })
    );
    assert_eq!(
      parse(&["events", "--config", "/c.yaml", "--since", "0", "--limit", "10000", "--json"]),
      Ok(CliCommand::Events { config: PathBuf::from("/c.yaml"), since: Some(0), limit: 10_000, json: true })
    );
    let bad: [&[&str]; 4] = [
      &["events"],
      &["events", "--config", "/c", "--since", "-1"],
      &["events", "--config", "/c", "--limit", "0"],
      &["events", "--config", "/c", "--limit", "10001"],
    ];
    for args in bad {
      assert!(parse(args).is_err(), "{args:?}");
    }
    assert_eq!(
      parse(&["daemon", "--config", "/c.yaml", "--dry-run"]),
      Ok(CliCommand::Daemon { config: PathBuf::from("/c.yaml"), effects: DaemonEffects::DryRun })
    );
    assert_eq!(
      parse(&["daemon", "--config", "/c.yaml", "--observe"]),
      Ok(CliCommand::Daemon { config: PathBuf::from("/c.yaml"), effects: DaemonEffects::Observe })
    );
    assert!(parse(&["daemon", "--config", "/c.yaml", "--observe", "--dry-run"]).is_err());
    assert!(parse(&["status", "--observe"]).is_err(), "--observe needs --config");
    assert!(parse(&["status", "--config", "/c.yaml", "--offline", "--dry-run"]).is_err());
    assert_eq!(
      parse(&["status", "--offline", "--config", "/c.yaml", "--repo", "o/r", "--json"]),
      Ok(CliCommand::Status {
        target: ControlTarget { socket: None, config: Some(PathBuf::from("/c.yaml")), effects: None },
        repo: Some(repo()),
        json: true,
        offline: true,
      })
    );
    assert_eq!(
      parse(&["validate-config", "--config", "/c.yaml", "--production"]),
      Ok(CliCommand::ValidateConfig { config: PathBuf::from("/c.yaml"), json: false, production: true })
    );
    assert_eq!(
      parse(&["launchd-plist", "--config", "/c.yaml", "--binary", "/b", "--path", "/usr/bin"]),
      Ok(CliCommand::LaunchdPlist {
        config: PathBuf::from("/c.yaml"),
        binary: PathBuf::from("/b"),
        path: "/usr/bin".to_string()
      })
    );
    assert_eq!(
      parse(&["acknowledge-orca-run", "--config", "/c.yaml", "--json"]),
      Ok(CliCommand::AcknowledgeOrcaRun { config: PathBuf::from("/c.yaml"), json: true })
    );
  }

  fn parse(args: &[&str]) -> Result<CliCommand, crate::UsageError> {
    parse_command(args.iter().map(OsString::from))
  }

  #[test]
  fn every_subcommand_answers_help_and_rejects_unknown_options() {
    for (name, _) in SUBCOMMANDS {
      assert_eq!(parse(&[name, "--help"]), Ok(CliCommand::Help), "{name}");
      assert!(parse(&[name, "--no-such-option"]).is_err(), "{name}");
      assert!(parse(&[name, "positional"]).is_err(), "{name}");
    }
    assert_eq!(parse(&["--help"]), Ok(CliCommand::Help));
    assert_eq!(parse(&["-h"]), Ok(CliCommand::Help));
    assert_eq!(parse(&["--version"]), Ok(CliCommand::Version));
    assert_eq!(parse(&["-V"]), Ok(CliCommand::Version));
    assert!(parse(&[]).is_err());
    assert!(parse(&["no-such-command"]).is_err());
    assert!(parse(&["--socket", "/s"]).is_err());
  }
}

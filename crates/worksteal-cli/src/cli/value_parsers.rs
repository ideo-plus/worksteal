//! オプションの値の型と範囲（設計書 §4.1）。範囲外はすべて使い方の誤り（64）。

use std::collections::BTreeSet;
use std::path::PathBuf;

use worksteal_domain::{IssueNumber, PrNumber, PriorityTier, RestrictedAction};
use worksteal_runtime::{ControlRequest, DaemonEffects, RepoId, TaskUlid};

use super::{ControlTarget, OptionSet, UsageError};

/// `--issues` の件数の上限。
const MAX_ISSUES: usize = 50;

/// `--repo <owner/name>`。
pub(crate) fn repo(set: &OptionSet) -> Result<RepoId, UsageError> {
  RepoId::parse(set.required_text("repo")?).map_err(|_| UsageError::new("--repo must be <owner>/<name>"))
}

/// 省略可の `--repo`。
pub(crate) fn optional_repo(set: &OptionSet) -> Result<Option<RepoId>, UsageError> {
  set
    .text("repo")?
    .map(|text| RepoId::parse(text).map_err(|_| UsageError::new("--repo must be <owner>/<name>")))
    .transpose()
}

/// `--task <ULID>`（26 文字）。
pub(crate) fn task(set: &OptionSet) -> Result<TaskUlid, UsageError> {
  TaskUlid::parse(set.required_text("task")?).map_err(|_| UsageError::new("--task must be a 26-character ULID"))
}

/// `--epoch <u64>`（0 は誤り）。
pub(crate) fn epoch(set: &OptionSet) -> Result<u64, UsageError> {
  set
    .required_text("epoch")?
    .parse::<u64>()
    .ok()
    .filter(|epoch| *epoch > 0)
    .ok_or(UsageError::new("--epoch must be a positive integer"))
}

/// `<n>`（`u32` の 1 以上）。
pub(crate) fn number(text: &str) -> Result<u64, UsageError> {
  text
    .parse::<u32>()
    .ok()
    .filter(|n| *n > 0)
    .map(u64::from)
    .ok_or(UsageError::new("a number must be a positive 32-bit integer"))
}

/// `--issues <n>[,<n>…]`（1〜50 件、重複なし）。
pub(crate) fn issues(set: &OptionSet) -> Result<Vec<IssueNumber>, UsageError> {
  let numbers = set.required_text("issues")?.split(',').map(number).collect::<Result<Vec<_>, _>>()?;
  let unique: BTreeSet<u64> = numbers.iter().copied().collect();
  if numbers.len() > MAX_ISSUES || unique.len() != numbers.len() {
    return Err(UsageError::new("--issues takes 1 to 50 distinct issue numbers"));
  }
  numbers.into_iter().map(|n| IssueNumber::new(n).map_err(|_| UsageError::new("invalid issue number"))).collect()
}

/// 省略可の `--parent-issue <n>`。
pub(crate) fn parent_issue(set: &OptionSet) -> Result<Option<IssueNumber>, UsageError> {
  set
    .text("parent-issue")?
    .map(|text| IssueNumber::new(number(text)?).map_err(|_| UsageError::new("invalid issue number")))
    .transpose()
}

/// 省略可の `--pr <n>`。
pub(crate) fn pr(set: &OptionSet) -> Result<Option<PrNumber>, UsageError> {
  set.text("pr")?.map(|text| PrNumber::new(number(text)?).map_err(|_| UsageError::new("invalid PR number"))).transpose()
}

/// `--priority <tier>`。
pub(crate) fn tier(text: &str) -> Result<PriorityTier, UsageError> {
  ControlRequest::tier_named(text)
    .ok_or(UsageError::new("--priority must be merge-queue-recovery, stale-pr-recovery, bug-first or normal"))
}

/// 省略可の `--request-action <action>`。
pub(crate) fn request_action(set: &OptionSet) -> Result<Option<RestrictedAction>, UsageError> {
  set
    .text("request-action")?
    .map(|text| ControlRequest::action_named(text).ok_or(UsageError::new("unknown --request-action")))
    .transpose()
}

/// 空でないパス。
pub(crate) fn path(set: &OptionSet, name: &str) -> Result<PathBuf, UsageError> {
  let value = set.required(name)?;
  if value.is_empty() {
    return Err(UsageError::new("a path must not be empty"));
  }
  Ok(PathBuf::from(value))
}

/// 省略可の空でないパス。
pub(crate) fn optional_path(set: &OptionSet, name: &str) -> Result<Option<PathBuf>, UsageError> {
  set.value(name).map(|_| path(set, name)).transpose()
}

/// `--socket`・`--config` から制御ソケットの指定を作る（場所は実行時に決める）。
pub(crate) fn target(set: &OptionSet) -> Result<ControlTarget, UsageError> {
  Ok(ControlTarget { socket: optional_path(set, "socket")?, config: optional_path(set, "config")?, effects: None })
}

/// `--observe`・`--dry-run`（同時指定は使い方の誤り）。どちらも無ければ `Production`。
pub(crate) fn effects(set: &OptionSet) -> Result<DaemonEffects, UsageError> {
  match (set.flag("observe"), set.flag("dry-run")) {
    | (true, true) => Err(UsageError::new("--observe and --dry-run cannot be combined")),
    | (true, false) => Ok(DaemonEffects::Observe),
    | (false, true) => Ok(DaemonEffects::DryRun),
    | (false, false) => Ok(DaemonEffects::Production),
  }
}

#[cfg(test)]
mod tests {
  use super::{number, tier};

  #[test]
  fn numbers_are_positive_u32() {
    assert_eq!(number("1"), Ok(1));
    assert_eq!(number("4294967295"), Ok(4_294_967_295));
    for bad in ["0", "-1", "4294967296", "", "1.5", " 1", "x"] {
      assert!(number(bad).is_err(), "{bad:?}");
    }
  }

  #[test]
  fn tiers_are_the_four_names() {
    for name in ["merge-queue-recovery", "stale-pr-recovery", "bug-first", "normal"] {
      assert!(tier(name).is_ok(), "{name}");
    }
    assert!(tier("Normal").is_err() && tier("").is_err());
  }
}

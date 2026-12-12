//! 1 サブコマンドの長いオプションを集める（重複・未知のオプション・位置引数は使い方の誤り）。

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};

use lexopt::{Arg, Parser};

use super::UsageError;

/// 集めたオプション。値を取るものと旗を分けて持つ。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptionSet {
  values: BTreeMap<&'static str, OsString>,
  flags: BTreeSet<&'static str>,
}

impl OptionSet {
  /// 残りの引数を読む。`--help`・`-h` を見たら `None`（使い方を出して 0）。
  pub fn collect(
    parser: &mut Parser,
    valued: &[&'static str],
    flags: &[&'static str],
  ) -> Result<Option<Self>, UsageError> {
    let mut set = Self::default();
    while let Some(arg) = parser.next()? {
      let name = match arg {
        | Arg::Short('h') | Arg::Long("help") => return Ok(None),
        | Arg::Long(name) => name,
        | Arg::Short(_) => return Err(UsageError::new("unknown option")),
        | Arg::Value(_) => return Err(UsageError::new("unexpected positional argument")),
      };
      if let Some(key) = valued.iter().copied().find(|key| *key == name) {
        let value = parser.value()?;
        if set.values.insert(key, value).is_some() {
          return Err(UsageError::new("an option was given more than once"));
        }
      } else if let Some(key) = flags.iter().copied().find(|key| *key == name) {
        if !set.flags.insert(key) {
          return Err(UsageError::new("an option was given more than once"));
        }
      } else {
        return Err(UsageError::new("unknown option"));
      }
    }
    Ok(Some(set))
  }

  /// 値（省略は `None`）。
  pub fn value(&self, name: &str) -> Option<&OsStr> {
    self.values.get(name).map(OsString::as_os_str)
  }

  /// 必須の値。
  pub fn required(&self, name: &str) -> Result<&OsStr, UsageError> {
    self.value(name).ok_or(UsageError::new("a required option is missing"))
  }

  /// UTF-8 の値（省略は `None`）。
  pub fn text(&self, name: &str) -> Result<Option<&str>, UsageError> {
    self.value(name).map(|value| value.to_str().ok_or(UsageError::new("a value is not valid UTF-8"))).transpose()
  }

  /// 必須の UTF-8 の値。
  pub fn required_text(&self, name: &str) -> Result<&str, UsageError> {
    self.text(name)?.ok_or(UsageError::new("a required option is missing"))
  }

  /// 旗が立っているか。
  pub fn flag(&self, name: &str) -> bool {
    self.flags.contains(name)
  }
}

#[cfg(test)]
mod tests {
  use std::ffi::OsString;

  use lexopt::Parser;

  use super::OptionSet;

  fn collect(args: &[&str]) -> Result<Option<OptionSet>, super::UsageError> {
    let mut parser = Parser::from_args(args.iter().map(OsString::from));
    OptionSet::collect(&mut parser, &["repo", "task"], &["json"])
  }

  #[test]
  fn collects_values_flags_and_help() {
    let set = collect(&["--repo", "o/r", "--task=T", "--json"]).expect("ok").expect("not help");
    assert_eq!(set.required_text("repo"), Ok("o/r"));
    assert_eq!(set.text("task"), Ok(Some("T")));
    assert!(set.flag("json") && !set.flag("other"));
    assert_eq!(set.text("missing"), Ok(None));
    assert!(set.required("missing").is_err());
    assert_eq!(collect(&["--repo", "o/r", "-h"]), Ok(None));
    assert_eq!(collect(&["--help"]), Ok(None));
  }

  #[test]
  fn duplicates_unknown_options_and_positionals_are_usage_errors() {
    for bad in [
      &["--repo", "a/b", "--repo", "c/d"][..],
      &["--json", "--json"],
      &["--other"],
      &["-x"],
      &["extra"],
      &["--repo"],
      &["--json=yes"],
    ] {
      assert!(collect(bad).is_err(), "{bad:?}");
    }
  }
}

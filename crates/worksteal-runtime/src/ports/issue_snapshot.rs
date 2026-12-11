//! Issue 1 件の観測。

use worksteal_domain::{IssueNumber, TimestampSecs};

/// GitHub から読んだ Issue 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueSnapshot {
  /// Issue 番号。
  pub number: IssueNumber,
  /// 閉じているか。
  pub closed: bool,
  /// `bug` ラベルがあるか。
  pub is_bug: bool,
  /// 除外ラベルがあるか。
  pub excluded_by_label: bool,
  /// 親 Issue。
  pub parent: Option<IssueNumber>,
  /// この Issue を塞いでいる Issue。
  pub blocked_by: Vec<IssueNumber>,
  /// GitHub 上の最終更新時刻。
  pub updated_at: TimestampSecs,
}

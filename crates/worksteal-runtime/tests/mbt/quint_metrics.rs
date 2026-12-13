//! Quint の `MetricsAndSafety` の計数。

use crate::itf_value::ItfValue;

/// 比べる 7 つの計数（ステップごとの増分で比べる）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuintMetrics {
  /// 旧世代の拒否。
  pub stale_epoch_rejections: u64,
  /// キー重複の拒否。
  pub duplicate_key_rejections: u64,
  /// Issue 衝突の拒否。
  pub issue_conflict_rejections: u64,
  /// PR 衝突の拒否。
  pub pr_conflict_rejections: u64,
  /// 再読込の失敗。
  pub reload_failures: u64,
  /// 担当 Orca Bot への通知。
  pub lieutenant_notifications: u64,
  /// 閉じ漏れの警告。
  pub close_leak_warnings: u64,
}

impl QuintMetrics {
  /// レコードから読む。
  pub fn parse(value: &ItfValue) -> Result<Self, String> {
    let n = |name: &str| value.field(name).and_then(ItfValue::uint);
    Ok(Self {
      stale_epoch_rejections: n("stale_epoch_rejections")?,
      duplicate_key_rejections: n("duplicate_key_rejections")?,
      issue_conflict_rejections: n("issue_conflict_rejections")?,
      pr_conflict_rejections: n("pr_conflict_rejections")?,
      reload_failures: n("reload_failures")?,
      lieutenant_notifications: n("lieutenant_notifications")?,
      close_leak_warnings: n("close_leak_warnings")?,
    })
  }

  /// `self - before`（各計数は単調増加）。
  pub const fn since(self, before: Self) -> Self {
    Self {
      stale_epoch_rejections: self.stale_epoch_rejections.saturating_sub(before.stale_epoch_rejections),
      duplicate_key_rejections: self.duplicate_key_rejections.saturating_sub(before.duplicate_key_rejections),
      issue_conflict_rejections: self.issue_conflict_rejections.saturating_sub(before.issue_conflict_rejections),
      pr_conflict_rejections: self.pr_conflict_rejections.saturating_sub(before.pr_conflict_rejections),
      reload_failures: self.reload_failures.saturating_sub(before.reload_failures),
      lieutenant_notifications: self.lieutenant_notifications.saturating_sub(before.lieutenant_notifications),
      close_leak_warnings: self.close_leak_warnings.saturating_sub(before.close_leak_warnings),
    }
  }
}

//! 再起動時に `RuntimeCore` へ戻す Shell 側の状態（ドメインの外の行）。

use worksteal_domain::TimestampSecs;

use super::DispatchRecord;
use crate::OutboxRecord;

/// `SqliteStore::load_shell` が返す行。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellRecords {
  /// 未完了の Outbox 行（確定順）。
  pub outbox: Vec<OutboxRecord>,
  /// タスクごとの最新の担当（世代の最大の行）。
  pub dispatches: Vec<DispatchRecord>,
  /// 処理済みの Webhook 配送（配送 ID の要約と受信時刻）。
  pub webhook_deliveries: Vec<(u64, TimestampSecs)>,
  /// これまでに記録した設定の再読込失敗の件数（通知のキーの通し番号を再起動をまたいで続ける）。
  pub reload_failures: u64,
  /// `scheduler_meta.config_hash`（未適用なら空文字）。
  pub config_hash: String,
}

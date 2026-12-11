//! 送り手への応答。

use worksteal_domain::DomainEffect;

use crate::{ConfigHash, GatewayError, MetricsSnapshot, ReportedViolation, TaskUlid};

/// 1 入力に対する応答。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlReply {
  /// 受け付けて確定した。
  Accepted,
  /// タスクを投入した。
  Enqueued(TaskUlid),
  /// 拒否した（状態は変わらない）。
  Rejected(GatewayError),
  /// 確定せずに試した結果の効果。
  Planned(Vec<DomainEffect>),
  /// 提示された世代は有効である。
  EpochValid,
  /// 設定を再読込した（新しい `config_hash` と、ホット再読込で変わったフィールドのパス。値は含めない）。
  Reloaded(ConfigHash, Vec<String>),
  /// 設定の再読込を拒否した（現行の設定のまま）。
  ReloadRejected(Vec<ReportedViolation>),
  /// `/metrics` の数値。
  Metrics(Box<MetricsSnapshot>),
}

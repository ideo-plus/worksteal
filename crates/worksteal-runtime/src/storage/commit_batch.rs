//! ドメインの差分と同じトランザクション（または Shell だけの小さなトランザクション）で書く行の束。

use worksteal_domain::TimestampSecs;

use super::{AuditRecord, DispatchRecord};
use crate::{ConfigHash, OutboxRecord, OutboxTransition};

/// 1 トランザクションで書く Shell 側の行。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommitBatch {
  /// この取引で適用したIssueの開閉と鮮度。
  pub issue_observations: Vec<super::IssueObservation>,
  /// 新着義務と受信世代の更新。
  pub refetch: Vec<super::RefetchOrder>,
  /// 観測適用と同じ取引で完了する義務。
  pub refetch_done: Option<super::WebhookKey>,
  /// 新しい Outbox 行（確定順）。既存のキーと重なる行は挿入せず、受領証で知らせる。
  pub outbox: Vec<OutboxRecord>,
  /// 既存の Outbox 行の状態遷移。
  pub transitions: Vec<OutboxTransition>,
  /// 監査行。
  pub audits: Vec<AuditRecord>,
  /// 担当の履歴（`(repo, worker, epoch)` で上書き）。
  pub dispatches: Vec<DispatchRecord>,
  /// 処理済みにした Webhook の配送（`delivery_id_hash`・受信時刻）。
  pub webhook: Option<(super::WebhookKey, TimestampSecs)>,
  /// 複数所有 PR の永続再取得義務に対応する派生キーの `webhook_dedup` 行。
  pub extra_webhooks: Vec<(super::WebhookKey, TimestampSecs)>,
  /// 適用した設定のハッシュ（`scheduler_meta.config_hash`）。ドメインのステップと一緒のときだけ書く。
  pub config_hash: Option<ConfigHash>,
}

impl CommitBatch {
  /// 書く行が 1 つもない。
  pub fn is_empty(&self) -> bool {
    self.issue_observations.is_empty()
      && self.refetch.is_empty()
      && self.refetch_done.is_none()
      && self.outbox.is_empty()
      && self.transitions.is_empty()
      && self.audits.is_empty()
      && self.dispatches.is_empty()
      && self.webhook.is_none()
      && self.extra_webhooks.is_empty()
      && self.config_hash.is_none()
  }
}

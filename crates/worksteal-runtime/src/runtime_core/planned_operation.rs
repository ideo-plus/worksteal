//! 計画の核（dry-run・観測モード）が確定せずに計画した 1 ステップ。

use serde_json::{Value, json};
use worksteal_domain::DomainEvent;

use crate::storage::domain_event_type;
use crate::{AuditRecord, OutboxRecord, RepoId};

/// 書かなかったステップの中身（構造化出力の 1 行）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedOperation {
  /// 確定していれば付いた確定番号（Shell だけの書き込みは直前の確定番号）。
  pub commit: u64,
  /// イベントを出したリポジトリ。
  pub repo: Option<RepoId>,
  /// 遷移のイベント。
  pub events: Vec<DomainEvent>,
  /// 積むはずだった Outbox 行（配送はしない）。
  pub outbox: Vec<OutboxRecord>,
  /// 書くはずだった監査行（D3 の作業ツリー検査待ち `WorktreeInspectionRequested` など）。
  pub audits: Vec<AuditRecord>,
}

impl PlannedOperation {
  /// 構造化ログに載せる要約：イベント名・Outbox の効果名とタスク（起動なら割当先のワーカー）・監査名だけ（本文や
  /// 外部の文字列を載せない）。
  pub fn summary(&self) -> Value {
    let outbox: Vec<Value> = self
      .outbox
      .iter()
      .map(|row| {
        let worker = match &row.payload {
          | crate::OutboxPayload::Launch(order) => Some(order.launch.worker.as_str()),
          | crate::OutboxPayload::Interrupt(_) | crate::OutboxPayload::Notice(_) => None,
        };
        json!({ "effect": row.payload.effect_type(), "task": row.task.as_ref().map(|t| t.as_str()), "worker": worker })
      })
      .collect();
    json!({
      "events": self.events.iter().map(domain_event_type).collect::<Vec<_>>(),
      "outbox": outbox,
      "audits": self.audits.iter().map(|audit| audit.event_type).collect::<Vec<_>>(),
    })
  }

  /// 割当などの判定（ドメインのイベントか Outbox 行）を含むか。監査行だけの計画は含まない。
  pub fn has_decisions(&self) -> bool {
    !self.events.is_empty() || !self.outbox.is_empty()
  }
}

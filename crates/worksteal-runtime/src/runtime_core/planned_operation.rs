//! `--dry-run` で確定せずに計画した 1 ステップ。

use worksteal_domain::DomainEvent;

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

//! `--dry-run` で確定せずに計画した 1 ステップ。

use worksteal_domain::DomainEvent;

use crate::{OutboxRecord, RepoId};

/// 書かなかったステップの中身（構造化出力の 1 行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedOperation {
  /// 確定していれば付いた確定番号。
  pub commit: u64,
  /// イベントを出したリポジトリ。
  pub repo: Option<RepoId>,
  /// 遷移のイベント。
  pub events: Vec<DomainEvent>,
  /// 積むはずだった Outbox 行（配送はしない）。
  pub outbox: Vec<OutboxRecord>,
}

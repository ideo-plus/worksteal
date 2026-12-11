//! Shell が書く監査行（拒否・再読込失敗・作業ツリー判定など、ドメインのイベントにならない出来事）。

use serde_json::Value;

use crate::{RepoId, TaskUlid};

/// `audit_events` の 1 行。`summary` に秘密値・差分本文を入れない。
#[derive(Debug, Clone, PartialEq)]
pub struct AuditRecord {
  /// 種類（`TransitionRejected`・`ConfigReloadRejected` など）。
  pub event_type: &'static str,
  /// 対象リポジトリ。
  pub repo: Option<RepoId>,
  /// 対象タスク。
  pub task: Option<TaskUlid>,
  /// 関係する世代。
  pub epoch: Option<u64>,
  /// 要約（JSON）。
  pub summary: Value,
}

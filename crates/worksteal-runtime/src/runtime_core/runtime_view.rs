//! 核の読み取り専用ビュー（メトリクスの描画・試験の検査）。

use std::collections::BTreeMap;

use worksteal_domain::SchedulerState;

use super::RuntimeCounters;
use crate::{CoreGateway, DispatchRecord, KeyInternTable, OutboxRecord, RepoId, TaskUlid, ValidatedConfig};

/// 核の状態への参照。
#[derive(Debug, Clone, Copy)]
pub struct RuntimeView<'a> {
  pub(super) gateway: &'a CoreGateway,
  pub(super) outbox: &'a [OutboxRecord],
  pub(super) counters: RuntimeCounters,
  pub(super) config: &'a ValidatedConfig,
  pub(super) dispatches: &'a BTreeMap<(RepoId, TaskUlid), DispatchRecord>,
}

impl<'a> RuntimeView<'a> {
  /// スケジューラ状態。
  pub const fn scheduler(&self) -> &'a SchedulerState {
    self.gateway.scheduler()
  }

  /// キー対応表。
  pub const fn interns(&self) -> &'a KeyInternTable {
    self.gateway.interns()
  }

  /// 確定済みのステップ数。
  pub const fn commit_seq(&self) -> u64 {
    self.gateway.commit_seq()
  }

  /// 未完了の Outbox 行（確定順）。
  pub const fn outbox(&self) -> &'a [OutboxRecord] {
    self.outbox
  }

  /// 計数。
  pub const fn counters(&self) -> RuntimeCounters {
    self.counters
  }

  /// タスクごとの最新の担当（ハートビートの標本を採る相手）。
  pub fn dispatches(&self) -> impl Iterator<Item = &'a DispatchRecord> + use<'a> {
    self.dispatches.values()
  }

  /// 有効な設定。
  pub const fn config(&self) -> &'a ValidatedConfig {
    self.config
  }
}

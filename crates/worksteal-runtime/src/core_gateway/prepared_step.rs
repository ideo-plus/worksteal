//! 永続化してから確定する、準備済みの遷移結果（copy-apply-swap の「copy-apply」側）。

use worksteal_domain::{
  DomainEffect, DomainEvent, FencingEpoch, GlobalHostBudget, RepoKey, RepoPool, TimestampSecs, TransitionOutcome,
};

use super::GatewayAudit;
use crate::{KeyInternTable, RepoId, StoreBinding};

/// 遷移を適用した後のプールの複製と、確定に必要な値。作れるのは `core_gateway` 配下だけである。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedStep {
  pub(super) binding: StoreBinding,
  pub(super) base_seq: u64,
  pub(super) prepared_at: TimestampSecs,
  pub(super) pools: Vec<RepoPool>,
  pub(super) removed: Vec<(RepoKey, RepoId)>,
  pub(super) next_epoch: FencingEpoch,
  pub(super) global_paused: bool,
  pub(super) host_budget: GlobalHostBudget,
  pub(super) interns: KeyInternTable,
  pub(super) outcome_repo: Option<RepoKey>,
  pub(super) outcome: TransitionOutcome,
  pub(super) audits: Vec<GatewayAudit>,
}

impl PreparedStep {
  pub(super) fn with_audit(mut self, audit: GatewayAudit) -> Self {
    self.audits.push(audit);
    self
  }

  /// 準備したゲートウェイを復元したストア（別のストアでは書かず、別のゲートウェイでは確定しない）。
  pub(crate) const fn binding(&self) -> StoreBinding {
    self.binding
  }

  /// 準備した時点の確定済みステップ数（`scheduler_meta.commit_seq` と一致しなければ書き込まない）。
  pub const fn base_seq(&self) -> u64 {
    self.base_seq
  }

  /// 準備した時刻。
  pub const fn prepared_at(&self) -> TimestampSecs {
    self.prepared_at
  }

  /// 遷移後のプール（追加・変更されたものだけ）。
  pub fn pools(&self) -> &[RepoPool] {
    &self.pools
  }

  /// 削除されたプール。
  pub fn removed(&self) -> &[(RepoKey, RepoId)] {
    &self.removed
  }

  /// 遷移後の `next_epoch`。
  pub const fn next_epoch(&self) -> FencingEpoch {
    self.next_epoch
  }

  /// 遷移後の `global_paused`。
  pub const fn global_paused(&self) -> bool {
    self.global_paused
  }

  /// 遷移後のキー対応表。
  pub const fn interns(&self) -> &KeyInternTable {
    &self.interns
  }

  /// イベントと効果を出したプール。
  pub const fn outcome_repo(&self) -> Option<RepoKey> {
    self.outcome_repo
  }

  /// ドメインのイベントを出さないゲートウェイ操作の監査記録（`prepare_batch` では操作の順）。
  pub(crate) fn gateway_audits(&self) -> &[GatewayAudit] {
    &self.audits
  }

  /// 遷移が出したイベント。
  pub fn events(&self) -> &[DomainEvent] {
    &self.outcome.events
  }

  /// 遷移が出した効果（Outbox に積む）。
  pub fn effects(&self) -> &[DomainEffect] {
    &self.outcome.effects
  }
}

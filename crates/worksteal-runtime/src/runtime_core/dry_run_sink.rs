//! `--dry-run` の書き込み口。何も書かず、確定するはずだったステップを計画として積む。

use worksteal_domain::{GlobalHostBudget, Permille, TimestampSecs};

use super::{CommitSink, PlannedOperation, RuntimeCore};
use crate::{
  CommitBatch, CommitReceipt, CoreGateway, HydrateError, HydrationInput, IdempotencyKey, PersistedStep, PreparedStep,
  ShellRecords, StoreError, ValidatedConfig,
};

/// 計画だけを積む書き込み口。書き込み可能な DB の接続を持たない。
#[derive(Debug, Default)]
pub struct DryRunSink {
  planned: Vec<PlannedOperation>,
  last_commit: u64,
}

impl DryRunSink {
  /// 計画したステップ（確定順）。
  pub fn planned(&self) -> &[PlannedOperation] {
    &self.planned
  }
}

impl CommitSink for DryRunSink {
  const EMITS_REQUESTS: bool = false;

  fn drain_planned(&mut self) -> Vec<PlannedOperation> {
    std::mem::take(&mut self.planned)
  }

  fn persist(&mut self, step: PreparedStep, batch: &CommitBatch) -> Result<CommitReceipt, StoreError> {
    let repo = step.outcome_repo().and_then(|key| step.interns().repo_id(key).cloned());
    self.last_commit = self.last_commit.max(step.base_seq()).saturating_add(1);
    self.planned.push(PlannedOperation {
      commit: self.last_commit,
      repo,
      events: step.events().to_vec(),
      outbox: batch.outbox.clone(),
      audits: batch.audits.clone(),
    });
    Ok(CommitReceipt { step: PersistedStep::planned(step), skipped: Vec::new() })
  }

  /// Shell だけの書き込みのうち、計画として読む価値のある行（Outbox 行と監査行）を積む。
  fn persist_side(&mut self, batch: &CommitBatch, _at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError> {
    if !batch.outbox.is_empty() || !batch.audits.is_empty() {
      self.planned.push(PlannedOperation {
        commit: self.last_commit,
        repo: None,
        events: Vec::new(),
        outbox: batch.outbox.clone(),
        audits: batch.audits.clone(),
      });
    }
    Ok(Vec::new())
  }

  /// dry-run は DB を書かない。
  fn prune(&mut self, _webhook_before: TimestampSecs, _audit_before: TimestampSecs) -> Result<(), StoreError> {
    Ok(())
  }

  fn latest_owner(
    &self,
    _repo: &crate::RepoId,
    _task: &crate::TaskUlid,
  ) -> Result<Option<crate::DispatchRecord>, StoreError> {
    Ok(None)
  }

  fn launch_confirmed(
    &self,
    _repo: &crate::RepoId,
    _task: &crate::TaskUlid,
    _epoch: worksteal_domain::FencingEpoch,
  ) -> Result<bool, StoreError> {
    Ok(false)
  }

  fn interrupt_state(&self, _key: &crate::IdempotencyKey) -> Result<super::InterruptState, crate::StoreError> {
    Ok(super::InterruptState::Pending)
  }

  fn dead_letter_interrupt(
    &self,
    _key: &crate::IdempotencyKey,
  ) -> Result<Option<crate::OutboxRecord>, crate::StoreError> {
    Ok(None)
  }

  /// dry-run は確定した行を持たない（核の未完了の行だけが数えられる）。
  fn outbox_counts(&self) -> Result<Vec<(String, u64)>, StoreError> {
    Ok(Vec::new())
  }
}

/// dry-run の核を組む。ポートを 1 つも受け取らず、DB は `ReadOnlySnapshot::load` が読んだ行（ドメインの状態と
/// Shell 側の行。前の担当があるタスクは D3 の検査待ちとして計画に出る）だけを使う。
///
/// ホスト資源は観測しないので、設定の上限に対して使用 0 の予算を置く（割当できる場合の計画を出す）。
pub fn build_dry_run(
  input: HydrationInput,
  shell: ShellRecords,
  config: ValidatedConfig,
) -> Result<RuntimeCore<DryRunSink>, HydrateError> {
  let limits = config.global_limits();
  let budget = GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(0).unwrap_or(limits.max_kern_num_files_ratio),
    max_kern_num_files_permille: limits.max_kern_num_files_ratio,
    active_lean_builds: 0,
    max_lean_builds: u16::from(limits.max_concurrent_lean_builds),
    active_apalache_runs: 0,
    max_apalache_runs: u16::from(limits.max_concurrent_apalache_runs),
  };
  let gateway = CoreGateway::hydrate(input, budget)?;
  let sink = DryRunSink { planned: Vec::new(), last_commit: gateway.commit_seq() };
  Ok(RuntimeCore::new(gateway, sink, config, shell))
}

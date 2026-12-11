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
}

impl DryRunSink {
  /// 計画したステップ（確定順）。
  pub fn planned(&self) -> &[PlannedOperation] {
    &self.planned
  }
}

impl CommitSink for DryRunSink {
  const EMITS_REQUESTS: bool = false;

  fn persist(&mut self, step: PreparedStep, batch: &CommitBatch) -> Result<CommitReceipt, StoreError> {
    let repo = step.outcome_repo().and_then(|key| step.interns().repo_id(key).cloned());
    self.planned.push(PlannedOperation {
      commit: step.base_seq().saturating_add(1),
      repo,
      events: step.events().to_vec(),
      outbox: batch.outbox.clone(),
    });
    Ok(CommitReceipt { step: PersistedStep::planned(step), skipped: Vec::new() })
  }

  fn persist_side(&mut self, _batch: &CommitBatch, _at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError> {
    Ok(Vec::new())
  }
}

/// dry-run の核を組む。ポートを 1 つも受け取らず、DB は `ReadOnlySnapshot::load` が読んだ行だけを使う。
///
/// ホスト資源は観測しないので、設定の上限に対して使用 0 の予算を置く（割当できる場合の計画を出す）。
pub fn build_dry_run(input: HydrationInput, config: ValidatedConfig) -> Result<RuntimeCore<DryRunSink>, HydrateError> {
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
  Ok(RuntimeCore::new(gateway, DryRunSink::default(), config, ShellRecords::default()))
}

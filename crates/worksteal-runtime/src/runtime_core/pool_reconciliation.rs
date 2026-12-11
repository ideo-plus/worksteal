//! 設定とプールの整合：起動直後（`Restarted`）と再読込で、設定の通りにプールとワーカーを揃えるコマンドを組む。

use std::collections::BTreeSet;

use serde_json::json;
use worksteal_domain::{RepoPool, TimestampSecs};

use super::commit_flow::rejection_audit;
use super::{CommitSink, RuntimeCore, RuntimeOutputs};
use crate::{
  AuditRecord, CommitBatch, GatewayCommand, GatewayError, IdError, KeyInternTable, PoolCommand, RepoId,
  RepositorySettings, ValidatedConfig, WorkerId,
};

impl<S: CommitSink> RuntimeCore<S> {
  /// hydrate の直後に 1 回：設定に合わせてプールを揃え（`config_hash` も記録し）、配送中だった行を戻す。
  pub(super) fn on_restarted(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let config = self.config.current().clone();
    match reconcile_commands(&self.gateway, &config) {
      | Ok(commands) => self.apply_reconciliation(commands, &config, now, out),
      | Err(error) => {
        let batch = CommitBatch { audits: vec![rejection_audit(None, None, &error)], ..CommitBatch::default() };
        self.record_side(batch, now, out);
      },
    }
    if out.fatal.is_none() {
      self.recover_in_flight(now, out);
    }
  }

  fn apply_reconciliation(
    &mut self,
    commands: Vec<GatewayCommand>,
    config: &ValidatedConfig,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let hash = config.config_hash();
    if commands.is_empty() && self.applied_hash == hash.to_hex() {
      return;
    }
    match self.gateway.prepare_batch(commands, now) {
      | Ok(step) => {
        self.commit_step(step, CommitBatch { config_hash: Some(hash), ..CommitBatch::default() }, out);
      },
      | Err(error) => {
        let audit = AuditRecord {
          event_type: "PoolReconciliationRejected",
          repo: None,
          task: None,
          epoch: None,
          summary: json!({ "error": error.to_string() }),
        };
        self.record_side(CommitBatch { audits: vec![audit], ..CommitBatch::default() }, now, out);
      },
    }
  }
}

/// 設定の通りにプールとワーカーを揃えるコマンド（削除 → 追加 → 枠の変更の順）。
///
/// ワーカーの名前は `<orca_repo_id>-w<n>`（`n` は 1 から、そのプールで未使用の最小値）。`orca_repo_id` は設定の中で
/// 一意なので、プールをまたいで重ならない。
pub(super) fn reconcile_commands(
  gateway: &crate::CoreGateway,
  config: &ValidatedConfig,
) -> Result<Vec<GatewayCommand>, GatewayError> {
  let scheduler = gateway.scheduler();
  let interns = gateway.interns();
  let wanted: BTreeSet<&str> = config.repositories().iter().map(|settings| settings.repo.as_str()).collect();
  let mut commands = Vec::new();
  for pool in &scheduler.pools {
    let repo = interns
      .repo_id(pool.repo_key)
      .ok_or_else(|| GatewayError::Interning(IdError::ConflictingMapping { id: pool.repo_key.get().to_string() }))?;
    if !wanted.contains(repo.as_str()) {
      commands.push(GatewayCommand::Pool(PoolCommand::Remove { repo: repo.clone() }));
    }
  }
  for settings in config.repositories() {
    let repo = RepoId::parse(&settings.repo).map_err(GatewayError::Interning)?;
    let pool = interns.repo_key(&repo).and_then(|key| scheduler.find_pool_index(key)).map(|i| &scheduler.pools[i]);
    commands.extend(pool_commands(&repo, settings, pool, interns)?);
  }
  Ok(commands)
}

fn pool_commands(
  repo: &RepoId,
  settings: &RepositorySettings,
  pool: Option<&RepoPool>,
  interns: &KeyInternTable,
) -> Result<Vec<GatewayCommand>, GatewayError> {
  let wanted = settings.max_workers.as_usize();
  let mut commands = Vec::new();
  let (slots_after, used) = match pool {
    | None => {
      commands.push(GatewayCommand::Pool(PoolCommand::Add { repo: repo.clone(), max_workers: settings.max_workers }));
      (0, Vec::new())
    },
    | Some(pool) => {
      if pool.max_workers != settings.max_workers {
        let command = PoolCommand::ReloadMaxWorkers { repo: repo.clone(), max_workers: settings.max_workers };
        commands.push(GatewayCommand::Pool(command));
      }
      let used: Vec<WorkerId> =
        pool.slots.iter().filter_map(|slot| interns.worker_id(slot.worker_key).cloned()).collect();
      (pool.slots.len().min(wanted), used)
    },
  };
  let mut n: usize = 0;
  for _ in slots_after..wanted {
    let worker = loop {
      n += 1;
      let candidate = WorkerId::parse(&format!("{}-w{n}", settings.orca_repo_id)).map_err(GatewayError::Interning)?;
      if !used.contains(&candidate) {
        break candidate;
      }
    };
    commands.push(GatewayCommand::Pool(PoolCommand::RegisterWorker { repo: repo.clone(), worker }));
  }
  Ok(commands)
}

//! `ControlInput::RenderMetrics`：核の状態と計数から `MetricsSnapshot` を組む（数値だけ。文字列化はしない）。

use worksteal_domain::TaskState;

use super::metric_tally::{Series, tier_name};
use super::{CommitSink, ControlReply, FatalError, RuntimeCore, RuntimeOutputs};
use crate::{MetricsSnapshot, RepoId};

impl<S: CommitSink> RuntimeCore<S> {
  /// ラベルの `repo` は有効な設定のリポジトリだけにする（外から来た名前でラベルの数を増やさない）。
  pub(super) fn render_metrics(&self, out: &mut RuntimeOutputs) {
    match self.metrics_snapshot() {
      | Ok(snapshot) => out.replies.push(ControlReply::Metrics(Box::new(snapshot))),
      | Err(error) => out.fatal = Some(error),
    }
  }

  fn metrics_snapshot(&self) -> Result<MetricsSnapshot, FatalError> {
    let mut snapshot = MetricsSnapshot::default();
    for settings in self.config.current().repositories() {
      let Ok(repo) = RepoId::parse(&settings.repo) else { continue };
      let Some(pool) = self.pool(&repo) else { continue };
      let name = repo.as_str().to_string();
      snapshot.active_workers.insert(name.clone(), u64::try_from(pool.busy_count()).unwrap_or(u64::MAX));
      for task in pool.tasks.iter().filter(|task| task.state == TaskState::Queued) {
        let tier = tier_name(task.override_priority.unwrap_or(task.priority));
        *snapshot.queue_depth.entry((name.clone(), tier)).or_insert(0) += 1;
      }
    }
    let configured = |repo: &RepoId| self.settings(repo).is_some();
    for (series, target) in [
      (Series::Steal, &mut snapshot.steals),
      (Series::Escalation, &mut snapshot.escalations),
      (Series::GateDenial, &mut snapshot.start_gate_denials),
    ] {
      for (repo, reason, value) in self.tally.series(series).filter(|(repo, ..)| configured(repo)) {
        target.insert((repo.as_str().to_string(), reason), value);
      }
    }
    for (repo, _, value) in self.tally.series(Series::StaleEpoch).filter(|(repo, ..)| configured(repo)) {
      snapshot.stale_epoch_rejections.insert(repo.as_str().to_string(), value);
    }
    snapshot.config_reload_failures = self.counters.config_reload_failures;
    let budget = &self.gateway.scheduler().host_budget;
    snapshot.host_kern_num_files_permille = u64::from(budget.kern_num_files_ratio_permille.get());
    snapshot.host_active_lean_builds = u64::from(budget.active_lean_builds);
    snapshot.host_active_apalache_runs = u64::from(budget.active_apalache_runs);
    snapshot.webhook_requests.insert("duplicate", self.counters.duplicate_webhooks);
    snapshot.webhook_requests.insert("ignored", self.counters.ignored_webhooks);
    self.outbox_entries(&mut snapshot)?;
    Ok(snapshot)
  }

  /// 確定した行は書き込み口から、書き込み口が数えない（dry-run）ときは核の未完了の行から数える。
  fn outbox_entries(&self, snapshot: &mut MetricsSnapshot) -> Result<(), FatalError> {
    let stored = self.sink.outbox_counts().map_err(FatalError::Store)?;
    for status in MetricsSnapshot::OUTBOX_STATUSES {
      snapshot.outbox_entries.insert(status, 0);
    }
    if stored.is_empty() {
      for row in self.outbox.rows() {
        let column = row.status.column();
        if let Some(status) = MetricsSnapshot::OUTBOX_STATUSES.into_iter().find(|s| *s == column) {
          *snapshot.outbox_entries.entry(status).or_insert(0) += 1;
        }
      }
      return Ok(());
    }
    for (column, count) in stored {
      if let Some(status) = MetricsSnapshot::OUTBOX_STATUSES.into_iter().find(|s| *s == column) {
        snapshot.outbox_entries.insert(status, count);
      }
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use crate::OutboxStatus;

  #[test]
  fn every_outbox_column_has_a_metric_label() {
    for status in [OutboxStatus::Pending, OutboxStatus::Delivered, OutboxStatus::DeadLetter, OutboxStatus::Superseded] {
      assert!(crate::MetricsSnapshot::OUTBOX_STATUSES.contains(&status.column()));
    }
  }
}

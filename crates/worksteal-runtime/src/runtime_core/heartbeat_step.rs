//! ワーカーの標本（複合ハートビート）とホスト資源の標本。

use worksteal_domain::{CompositeHeartbeatSignal, FencingEpoch, GlobalHostBudget, Permille, TimestampSecs};

use super::{CommitSink, HeartbeatInput, RuntimeCore, RuntimeOutputs};
use crate::{
  GatewayCommand, HostBudgetSample, OrcaStatusSample, PoolCommand, PortError, RepoId, WorkerCommand, WorkerId,
};

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn on_heartbeat(&mut self, input: HeartbeatInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | HeartbeatInput::WorkerSampled { repo, worker, epoch, status, activity } => {
        self.remember_sample(&repo, &worker, epoch, status);
        let OrcaStatusSample::Known(orca_status) = status else {
          self.counters.unknown_status_samples = self.counters.unknown_status_samples.saturating_add(1);
          return;
        };
        if self.leased_epoch(&repo, &worker) != Some(epoch) {
          self.counters.stale_samples = self.counters.stale_samples.saturating_add(1);
          return;
        }
        let Some(settings) = self.settings(&repo) else { return };
        let command = WorkerCommand::EvaluateHeartbeat {
          worker,
          signal: CompositeHeartbeatSignal {
            orca_status,
            has_worktree_process: activity.has_worktree_process,
            has_heavy_queue_job: activity.has_heavy_queue_job,
          },
          heartbeat_policy: settings.heartbeat,
          retry_policy: settings.retry.clone(),
        };
        self.apply_command(GatewayCommand::Worker { repo, command }, now, out);
      },
      | HeartbeatInput::HostSampled(sample) => {
        let budget = self.host_budget(sample);
        self.apply_command(GatewayCommand::Pool(PoolCommand::SetHostBudget { budget }), now, out);
      },
    }
  }

  /// 標本を `(repo, worker, epoch)` ごとに覚える（REV46-015。スロットのワーカー ID はタスクをまたいで使い回すので、
  /// 今の担当の標本で旧担当の終了の標本を上書きしない）。どの担当の記録にもない世代の標本は捨てる。
  fn remember_sample(&mut self, repo: &RepoId, worker: &WorkerId, epoch: FencingEpoch, status: OrcaStatusSample) {
    self.samples.insert((repo.clone(), worker.clone(), epoch), status);
    let dispatches = &self.dispatches;
    self.samples.retain(|(repo, worker, epoch), _| {
      dispatches.values().any(|record| record.repo == *repo && record.worker == *worker && record.epoch == *epoch)
    });
  }

  /// ワーカーが今持つリースの世代（なければ `None`）。標本の世代と一致したときだけ複合ハートビートを評価する。
  fn leased_epoch(&self, repo: &RepoId, worker: &WorkerId) -> Option<FencingEpoch> {
    let worker_key = self.gateway.interns().worker_key(worker)?;
    self
      .pool(repo)?
      .tasks
      .iter()
      .filter_map(|task| task.active_lease)
      .find(|lease| lease.worker_key == worker_key)
      .map(|lease| lease.epoch)
  }

  /// 標本と設定の上限から予算を組む。取得に失敗したら割当を止める上限値を置く（安全側）。
  fn host_budget(&self, sample: Result<HostBudgetSample, PortError>) -> GlobalHostBudget {
    let limits = self.config.current().global_limits();
    let max_lean = u16::from(limits.max_concurrent_lean_builds);
    let max_apalache = u16::from(limits.max_concurrent_apalache_runs);
    let (ratio, lean, apalache) = match sample {
      | Ok(sample) => (sample.kern_num_files_ratio, sample.active_lean_builds, sample.active_apalache_runs),
      | Err(_) => (Permille::new(Permille::MAX).unwrap_or(limits.max_kern_num_files_ratio), max_lean, max_apalache),
    };
    GlobalHostBudget {
      kern_num_files_ratio_permille: ratio,
      max_kern_num_files_permille: limits.max_kern_num_files_ratio,
      active_lean_builds: lean,
      max_lean_builds: max_lean,
      active_apalache_runs: apalache,
      max_apalache_runs: max_apalache,
    }
  }
}

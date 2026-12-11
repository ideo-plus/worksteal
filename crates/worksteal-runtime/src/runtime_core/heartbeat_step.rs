//! ワーカーの標本（複合ハートビート）とホスト資源の標本。

use worksteal_domain::{CompositeHeartbeatSignal, FencingEpoch, GlobalHostBudget, Permille, TimestampSecs};

use super::{CommitSink, HeartbeatInput, RuntimeCore, RuntimeOutputs};
use crate::{
  GatewayCommand, HostBudgetSample, OrcaStatusSample, PoolCommand, PortError, RepoId, WorkerCommand, WorkerId,
};

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn on_heartbeat(&mut self, input: HeartbeatInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | HeartbeatInput::WorkerSampled { repo, worker, status, activity } => {
        if let Some(epoch) = self.sampled_epoch(&repo, &worker) {
          self.samples.insert((repo.clone(), worker.clone()), (epoch, status));
        }
        let OrcaStatusSample::Known(orca_status) = status else {
          self.counters.unknown_status_samples = self.counters.unknown_status_samples.saturating_add(1);
          return;
        };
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

  /// 標本が表す世代：ワーカーが今リースを持つならその世代、なければ最後に配送へ出したそのワーカーの世代
  /// （サンプラーはその dispatch の状態を見ている）。N13 の終了判定は、旧担当の世代の標本でだけ行う。
  fn sampled_epoch(&self, repo: &RepoId, worker: &WorkerId) -> Option<FencingEpoch> {
    let worker_key = self.gateway.interns().worker_key(worker);
    let leased = self.pool(repo).and_then(|pool| {
      pool.tasks.iter().filter_map(|task| task.active_lease).find(|lease| Some(lease.worker_key) == worker_key)
    });
    leased
      .map(|lease| lease.epoch)
      .or_else(|| self.dispatches.values().filter(|d| &d.repo == repo && &d.worker == worker).map(|d| d.epoch).max())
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

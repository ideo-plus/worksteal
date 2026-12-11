//! Quint の 11 変数を型つきで持つ。

use std::collections::BTreeMap;

use crate::itf_state::ItfState;
use crate::itf_value::ItfValue;
use crate::quint_github::QuintGitHub;
use crate::quint_metrics::QuintMetrics;
use crate::quint_repo::QuintRepo;
use crate::quint_task::QuintTask;
use crate::quint_worker::QuintWorker;

/// ホスト資源（`kern_num_files_permille`・Lean・Apalache の同時数）。
pub type HostResources = (u64, u64, u64);

/// 1 つの Quint 状態。`ghost` は比べないので持たない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuintState {
  /// `tasks`。
  pub tasks: BTreeMap<u64, QuintTask>,
  /// `workers`。
  pub workers: BTreeMap<u64, QuintWorker>,
  /// `repo_configs`。
  pub repos: BTreeMap<u64, QuintRepo>,
  /// `global_paused`。
  pub global_paused: bool,
  /// `dry_run`。
  pub dry_run: bool,
  /// `host_res`。
  pub host: HostResources,
  /// `github`。
  pub github: QuintGitHub,
  /// `next_epoch`（最後に発行した世代）。
  pub next_epoch: u64,
  /// `now`。
  pub now: u64,
  /// `metrics` の計数。
  pub metrics: QuintMetrics,
  /// `metrics.processed_webhook_ids` の要素数。
  pub processed_webhooks: u64,
  /// `ghost` を除く全変数（状態を変えたステップの判定に使う）。
  without_ghost: BTreeMap<String, ItfValue>,
}

impl QuintState {
  /// ITF の状態から読む。`.fail()` の印は `None`。
  pub fn from_itf(state: &ItfState) -> Result<Option<Self>, String> {
    match state {
      | ItfState::Disabled => Ok(None),
      | ItfState::Enabled { vars, .. } => Self::parse(vars).map(Some),
    }
  }

  fn parse(vars: &BTreeMap<String, ItfValue>) -> Result<Self, String> {
    let var = |name: &str| vars.get(name).ok_or_else(|| format!("missing variable {name}"));
    let tasks = keyed(var("tasks")?, QuintTask::parse)?;
    let workers = keyed(var("workers")?, QuintWorker::parse)?;
    let repos = keyed(var("repo_configs")?, QuintRepo::parse)?;
    let host = var("host_res")?;
    let metrics = var("metrics")?;
    let mut without_ghost = vars.clone();
    without_ghost.remove("ghost");
    Ok(Self {
      tasks,
      workers,
      repos,
      global_paused: var("global_paused")?.bool()?,
      dry_run: var("dry_run")?.bool()?,
      host: (
        host.field("kern_num_files_permille")?.uint()?,
        host.field("concurrent_lean_builds")?.uint()?,
        host.field("concurrent_apalache_runs")?.uint()?,
      ),
      github: QuintGitHub::parse(var("github")?)?,
      next_epoch: var("next_epoch")?.uint()?,
      now: var("now")?.uint()?,
      metrics: QuintMetrics::parse(metrics)?,
      processed_webhooks: u64::try_from(metrics.field("processed_webhook_ids")?.set()?.len())
        .map_err(|error| error.to_string())?,
      without_ghost,
    })
  }

  /// `ghost` を除いて状態が変わったか。
  pub fn changed_from(&self, before: &Self) -> bool {
    self.without_ghost != before.without_ghost
  }

  /// タスク。
  pub fn task(&self, key: u64) -> Result<&QuintTask, String> {
    self.tasks.get(&key).ok_or_else(|| format!("Quint task {key} does not exist"))
  }

  /// ワーカー。
  pub fn worker(&self, id: u64) -> Result<&QuintWorker, String> {
    self.workers.get(&id).ok_or_else(|| format!("Quint worker {id} does not exist"))
  }

  /// リポジトリ。
  pub fn repo(&self, id: u64) -> Result<&QuintRepo, String> {
    self.repos.get(&id).ok_or_else(|| format!("Quint repo {id} does not exist"))
  }

  /// Quint の `hostResourcesWithinLimits`。
  pub const fn host_within_limits(&self) -> bool {
    self.host.0 < 500 && self.host.1 < 1 && self.host.2 < 1
  }
}

fn keyed<T>(value: &ItfValue, parse: fn(&ItfValue) -> Result<T, String>) -> Result<BTreeMap<u64, T>, String> {
  value.map()?.iter().map(|(key, item)| Ok((key.uint()?, parse(item)?))).collect()
}

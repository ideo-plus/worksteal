//! 台本どおりに答えるホスト資源。

use std::collections::{BTreeMap, VecDeque};

use super::HostCall;
use crate::{ActivityProbe, HostBudgetPort, HostBudgetSample, PortError, WorktreeActivity, WorktreePath};

/// 台本どおりに答えるホスト資源。活動を置いていない作業ツリーは「活動なし」を返す。
#[derive(Debug)]
pub struct FakeHostBudget {
  sample: HostBudgetSample,
  activities: BTreeMap<WorktreePath, WorktreeActivity>,
  budget_failures: VecDeque<PortError>,
  activity_failures: VecDeque<PortError>,
  calls: Vec<HostCall>,
}

impl FakeHostBudget {
  /// 常に `sample` を返すホストを作る。
  pub fn new(sample: HostBudgetSample) -> Self {
    Self {
      sample,
      activities: BTreeMap::new(),
      budget_failures: VecDeque::new(),
      activity_failures: VecDeque::new(),
      calls: Vec::new(),
    }
  }

  /// 観測値を差し替える。
  pub const fn set_sample(&mut self, sample: HostBudgetSample) {
    self.sample = sample;
  }

  /// 作業ツリーの活動を固定する。
  pub fn set_activity(&mut self, worktree: WorktreePath, activity: WorktreeActivity) {
    self.activities.insert(worktree, activity);
  }

  /// 次の `sample_budget` 1 回を `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next_budget(&mut self, error: PortError) {
    self.budget_failures.push_back(error);
  }

  /// 次の `probe_activity` 1 回を `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next_activity(&mut self, error: PortError) {
    self.activity_failures.push_back(error);
  }

  /// 呼び出し記録。
  pub fn calls(&self) -> &[HostCall] {
    &self.calls
  }
}

impl HostBudgetPort for FakeHostBudget {
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError> {
    self.calls.push(HostCall::Budget);
    self.budget_failures.pop_front().map_or(Ok(self.sample), Err)
  }

  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError> {
    self.calls.push(HostCall::Activity(worktree.clone()));
    if let Some(error) = self.activity_failures.pop_front() {
      return Err(error);
    }
    Ok(self.activities.get(worktree).copied().unwrap_or_default())
  }

  fn probe_activities(&mut self, worktrees: &[WorktreePath]) -> ActivityProbe {
    self.calls.push(HostCall::Activities(worktrees.to_vec()));
    let failure = self.activity_failures.pop_front();
    let activities = worktrees.iter().map(|worktree| self.activities.get(worktree).copied().unwrap_or_default());
    let activities = if failure.is_some() {
      activities.map(|activity| WorktreeActivity { has_worktree_process: false, ..activity }).collect()
    } else {
      activities.collect()
    };
    ActivityProbe { activities, process_scan_failure: failure }
  }
}

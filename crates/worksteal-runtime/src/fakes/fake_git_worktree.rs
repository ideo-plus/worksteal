//! 台本どおりに答える Git 作業ツリー。

use std::collections::{BTreeMap, VecDeque};

use worksteal_domain::FencingEpoch;

use super::GitCall;
use crate::{ChildWorktreePlan, GitWorktreePort, PortError, PortErrorKind, TaskUlid, WorktreeInspection, WorktreePath};

/// 台本どおりに答える Git 作業ツリー。
///
/// 検査結果を台本に置いていないパスは `Rejected` で失敗する（核は失敗を「引き継ぎ不能」として安全側に扱う）。
/// 子作業ツリーは `root` の直下に `child-<n>` として作り、同じ計画には同じパスを返す。
#[derive(Debug)]
pub struct FakeGitWorktree {
  root: WorktreePath,
  inspections: BTreeMap<WorktreePath, WorktreeInspection>,
  inspect_failures: VecDeque<PortError>,
  prepare_failures: VecDeque<PortError>,
  guard_failures: VecDeque<PortError>,
  prepared: Vec<(ChildWorktreePlan, WorktreePath)>,
  guards: Vec<(WorktreePath, TaskUlid, FencingEpoch)>,
  calls: Vec<GitCall>,
}

impl FakeGitWorktree {
  /// 子作業ツリーを `root` の直下に作る Git を作る。
  pub fn new(root: WorktreePath) -> Self {
    Self {
      root,
      inspections: BTreeMap::new(),
      inspect_failures: VecDeque::new(),
      prepare_failures: VecDeque::new(),
      guard_failures: VecDeque::new(),
      prepared: Vec::new(),
      guards: Vec::new(),
      calls: Vec::new(),
    }
  }

  /// パスの検査結果を固定する。
  pub fn set_inspection(&mut self, path: WorktreePath, inspection: WorktreeInspection) {
    self.inspections.insert(path, inspection);
  }

  /// 次の `inspect_worktree` 1 回を `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next_inspect(&mut self, error: PortError) {
    self.inspect_failures.push_back(error);
  }

  /// 次の `prepare_child_worktree` 1 回を、作らずに `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next_prepare(&mut self, error: PortError) {
    self.prepare_failures.push_back(error);
  }

  /// 次の `install_push_guard` 1 回を、設置せずに `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next_guard(&mut self, error: PortError) {
    self.guard_failures.push_back(error);
  }

  /// 作った子作業ツリーの数（同じ計画の再実行は数えない）。
  pub fn prepared_count(&self) -> usize {
    self.prepared.len()
  }

  /// 設置した pre-push 防護（再設置も 1 件ずつ記録する）。
  pub fn guards(&self) -> &[(WorktreePath, TaskUlid, FencingEpoch)] {
    &self.guards
  }

  /// 呼び出し記録。
  pub fn calls(&self) -> &[GitCall] {
    &self.calls
  }
}

impl GitWorktreePort for FakeGitWorktree {
  fn inspect_worktree(&mut self, target: &WorktreePath) -> Result<WorktreeInspection, PortError> {
    self.calls.push(GitCall::Inspect(target.clone()));
    if let Some(error) = self.inspect_failures.pop_front() {
      return Err(error);
    }
    self.inspections.get(target).cloned().ok_or_else(|| PortError::new(PortErrorKind::Rejected, "unscripted worktree"))
  }

  fn prepare_child_worktree(&mut self, plan: &ChildWorktreePlan) -> Result<WorktreePath, PortError> {
    self.calls.push(GitCall::PrepareChild(plan.clone()));
    if let Some(error) = self.prepare_failures.pop_front() {
      return Err(error);
    }
    if let Some((_, path)) = self.prepared.iter().find(|(known, _)| known == plan) {
      return Ok(path.clone());
    }
    let name = format!("child-{}", self.prepared.len().saturating_add(1));
    let path = self.root.child(&name).map_err(|e| PortError::new(PortErrorKind::Malformed, &e.to_string()))?;
    self.prepared.push((plan.clone(), path.clone()));
    Ok(path)
  }

  fn install_push_guard(
    &mut self,
    worktree: &WorktreePath,
    task: &TaskUlid,
    epoch: FencingEpoch,
  ) -> Result<(), PortError> {
    self.calls.push(GitCall::InstallGuard { worktree: worktree.clone(), task: task.clone(), epoch });
    if let Some(error) = self.guard_failures.pop_front() {
      return Err(error);
    }
    self.guards.push((worktree.clone(), task.clone(), epoch));
    Ok(())
  }
}

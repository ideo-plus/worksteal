//! 外部判定の待ち（起動前ゲートと作業ツリー検査）。1 回の割当でだけ消費する。

use std::collections::BTreeMap;

use worksteal_domain::TimestampSecs;

use crate::{PortError, RepoId, TaskUlid, WorktreeInspection};

/// 作業ツリー検査の状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InspectionSlot {
  /// 検査を要求した。
  Requested,
  /// 結果が来た（次にそのタスクを割り当てるときに消費する）。
  Done(Result<WorktreeInspection, PortError>),
}

/// プールごとのゲートの問い合わせ中の時刻と、タスクごとの作業ツリー検査。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PendingAssignments {
  gates: BTreeMap<RepoId, TimestampSecs>,
  inspections: BTreeMap<(RepoId, TaskUlid), InspectionSlot>,
}

impl PendingAssignments {
  pub(crate) fn gate_requested_at(&self, repo: &RepoId) -> Option<TimestampSecs> {
    self.gates.get(repo).copied()
  }

  pub(crate) fn request_gate(&mut self, repo: &RepoId, now: TimestampSecs) {
    self.gates.insert(repo.clone(), now);
  }

  pub(crate) fn clear_gate(&mut self, repo: &RepoId) -> Option<TimestampSecs> {
    self.gates.remove(repo)
  }

  pub(crate) fn take_inspection(&mut self, repo: &RepoId, task: &TaskUlid) -> Option<InspectionSlot> {
    self.inspections.remove(&(repo.clone(), task.clone()))
  }

  pub(crate) fn set_inspection(&mut self, repo: &RepoId, task: &TaskUlid, slot: InspectionSlot) {
    self.inspections.insert((repo.clone(), task.clone()), slot);
  }

  pub(crate) fn is_inspection_requested(&self, repo: &RepoId, task: &TaskUlid) -> bool {
    matches!(self.inspections.get(&(repo.clone(), task.clone())), Some(InspectionSlot::Requested))
  }
}

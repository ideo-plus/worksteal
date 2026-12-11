//! `FakeOrca` の呼び出し記録。

use crate::{DispatchId, RepoId, WorkerLaunch};

/// `FakeOrca` が受けた呼び出し。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrcaCall {
  /// `check_start_gate`。
  Gate(RepoId),
  /// `record_start`。
  RecordStart(RepoId),
  /// `start_worker`（再要求も 1 件ずつ記録する）。
  Start(Box<WorkerLaunch>),
  /// `worker_status`。
  Status(DispatchId),
  /// `stop_worker`。
  Stop(DispatchId),
}

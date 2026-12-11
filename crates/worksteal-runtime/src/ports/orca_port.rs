//! Orca（ワーカーの起動・状態・停止と起動前ゲート）の操作口。

use super::{DispatchId, OrcaStatusSample, PortError, StartGateVerdict, WorkerLaunch};
use crate::RepoId;

/// Orca のワーカー操作。
pub trait OrcaPort {
  /// `claude-start-gate` の起動前判定。失敗・タイムアウトを含め、許可以外はすべて `Denied` にする（`Err` を返さない）。
  /// 核はエポック発行の前に呼び、`Allowed` のときだけそのプールで割当を 1 回行う。
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict;

  /// 起動直後に記録する（`claude-start-gate record-start`）。
  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError>;

  /// ワーカーを起動し、その dispatch ID を返す。
  ///
  /// 冪等性の契約：同じ `launch.idempotency_key` の再要求は、前回起動した dispatch の ID を返し、2 本目を起動しない。
  /// `worker-start` の応答を失った（タイムアウト・プロセス異常終了）後の再試行でも成り立たなければならない。
  /// 実アダプタは、冪等キーから決定的に導いた作業ツリー名でワーカーを起動し、起動の前に `worker-list` を
  /// その名前で照合して、既に起動済みならその dispatch ID を返すことでこれを実現する。
  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError>;

  /// 状態を読む。語彙に当てはまらない値は `OrcaStatusSample::Unknown` にする。
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError>;

  /// 停止する。停止済みなら `Ok`。
  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError>;
}

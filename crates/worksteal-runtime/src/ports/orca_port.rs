//! Orca（ワーカーの起動・状態・停止と起動前ゲート）の操作口。

use super::{DispatchId, OrcaStatusSample, PortError, StartGateVerdict, StartReceipt, WorkerLaunch, WorkerLookup};
use crate::RepoId;

/// Orca のワーカー操作。
pub trait OrcaPort {
  /// `claude-start-gate` の起動前判定。失敗・タイムアウトを含め、許可以外はすべて `Denied` にする（`Err` を返さない）。
  /// 核はエポック発行の前に呼び、`Allowed` のときだけそのプールで割当を 1 回行う。
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict;

  /// 起動直後に記録する（`claude-start-gate record-start`）。
  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError>;

  /// 永続化された `orca_repo_id` を使って起動直後に記録する（設定削除後も元の表示名を解決する）。
  fn record_start_for(&mut self, repo: &RepoId, _orca_repo_id: &str) -> Result<(), PortError> {
    self.record_start(repo)
  }

  /// ワーカーを起動し、その dispatch ID を返す。
  ///
  /// 冪等性の契約：同じ `launch.idempotency_key` の再要求は、前回起動した dispatch の ID を返し、2 本目を起動しない。
  /// `worker-start` の応答を失った（タイムアウト・プロセス異常終了）後の再試行でも成り立たなければならない。
  /// 実アダプタは、起動の前に毎回 `worker-list` を照合し、既に起動済みならその dispatch ID を返す。
  /// 照合に使う印は `launch.idempotency_key`（または `task`＋`epoch`）に一意に結び付いたものに限り、
  /// 作業ツリーの名前やパスだけでは照合しない。`WorktreeAssignment::Existing` の引き継ぎでは、
  /// 旧担当（古いエポック）の dispatch が同じ作業ツリーに残っており、それを起動済みと取り違えるためである。
  /// 一致する dispatch が無いと確定したときだけ新規に起動し、一覧の取得失敗などで判別できないときは
  /// 起動せずに `PortErrorKind::Unavailable` を返す。
  /// 応答を失ったときだけ探す設計（3de §3.2）より強く、起動後・記録前のクラッシュも同じ照合で覆う。
  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError>;

  /// 停止を観測しながら起動し、dispatch の取得元を返す。未開始で中断した場合だけ `Ok(None)` を返す。
  /// 元の応答か確かめられないポートでは、照合で得た dispatch と同じ保留条件を使う。
  fn start_worker_until(
    &mut self,
    launch: &WorkerLaunch,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<Option<StartReceipt>, PortError> {
    if stop() { Ok(None) } else { self.start_worker(launch).map(|id| Some(StartReceipt::Located(id))) }
  }

  /// 照合・送信前にローカル引数を検証する。既定のポートは準備済みの値をそのまま使用する。
  fn validate_prepared(&self, _launch: &WorkerLaunch, _agent: &str) -> Result<(), PortError> {
    Ok(())
  }

  /// 送信後の結果が判別できないときは StartUnconfirmed を返す。
  /// 配送時に再認可されたagentで起動する。agentを選択しない試験ポートは通常の起動を使う。
  fn start_authorized(
    &mut self,
    launch: &WorkerLaunch,
    _agent: &str,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<Option<StartReceipt>, PortError> {
    self.start_worker_until(launch, stop)
  }

  /// 起動を行わずに、同じ配送キーで開始した担当だけを探す。`run` を指定したときはその Run だけを照合する。
  fn lookup_worker(
    &mut self,
    key: &crate::IdempotencyKey,
    run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<WorkerLookup, PortError>;

  /// 状態を読む。語彙に当てはまらない値は `OrcaStatusSample::Unknown` にする。
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError>;

  /// `stop_unknown` 発生後の監視用：`worker-show --full` でプロセス終了（`exited`）が証明できたか。
  fn is_worker_exited(&mut self, dispatch: &DispatchId) -> Result<bool, PortError> {
    Ok(matches!(
      self.worker_status(dispatch)?,
      OrcaStatusSample::Known(
        worksteal_domain::OrcaWorkerStatus::Completed | worksteal_domain::OrcaWorkerStatus::Errored
      )
    ))
  }

  /// 停止する。停止済みなら `Ok`。
  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError>;
}

//! 台本どおりに答え、冪等キーで起動を重複排除する Orca。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use worksteal_domain::OrcaWorkerStatus;

use super::OrcaCall;
use crate::{
  DispatchId, IdempotencyKey, OrcaPort, OrcaStatusPort, OrcaStatusSample, PortError, PortErrorKind, RepoId,
  StartGateVerdict, WorkerLaunch,
};

/// `start_worker` の台本 1 件。
#[derive(Debug)]
enum StartScript {
  /// 起動せずに失敗する。
  Fail(PortError),
  /// 起動したうえで応答を失う（`Unavailable` を返す）。
  AcceptThenLose,
}

/// 台本どおりに答える Orca。
///
/// `start_worker` は冪等キーごとに 1 つの dispatch を発行し、同じキーの再要求には同じ ID を返す。
/// 呼び出し回数（`calls`）と意味上の起動回数（`distinct_starts`）を別に数える。
#[derive(Debug, Default)]
pub struct FakeOrca {
  lookup_failures: BTreeMap<IdempotencyKey, PortError>,
  gates: BTreeMap<RepoId, StartGateVerdict>,
  record_failures: VecDeque<PortError>,
  start_script: VecDeque<StartScript>,
  status_failures: VecDeque<PortError>,
  lookup_unavailable: bool,
  stop_failures: VecDeque<PortError>,
  statuses: BTreeMap<DispatchId, OrcaStatusSample>,
  issued: BTreeMap<IdempotencyKey, DispatchId>,
  stopped: BTreeSet<DispatchId>,
  next_dispatch: u64,
  calls: Vec<OrcaCall>,
}

impl FakeOrca {
  /// すべてを許可する Orca を作る。
  pub fn new() -> Self {
    Self::default()
  }

  /// リポジトリの起動前判定を固定する（既定は `Allowed`）。
  pub fn set_gate(&mut self, repo: RepoId, verdict: StartGateVerdict) {
    self.gates.insert(repo, verdict);
  }

  /// 指定した起動キーの次の照合を失敗させる。
  pub fn fail_next_lookup(&mut self, key: IdempotencyKey, error: PortError) {
    self.lookup_failures.insert(key, error);
  }

  /// 次の `record_start` 1 回を失敗させる。
  pub fn fail_next_record(&mut self, error: PortError) {
    self.record_failures.push_back(error);
  }

  /// 次の `start_worker` 1 回を、起動せずに失敗させる。
  pub fn fail_next_start(&mut self, error: PortError) {
    self.start_script.push_back(StartScript::Fail(error));
  }

  /// 次の `start_worker` 1 回で、起動したうえで応答を失わせる（再試行の冪等性を試す）。
  pub fn lose_next_start_response(&mut self) {
    self.start_script.push_back(StartScript::AcceptThenLose);
  }

  /// 次の `worker_status` 1 回を `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next_status(&mut self, error: PortError) {
    self.status_failures.push_back(error);
  }

  /// 起動の照合一覧を取得できるかを設定する。
  pub fn set_lookup_unavailable(&mut self, unavailable: bool) {
    self.lookup_unavailable = unavailable;
  }

  /// 次の `stop_worker` 1 回を、停止せずに `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next_stop(&mut self, error: PortError) {
    self.stop_failures.push_back(error);
  }

  /// dispatch の状態を固定する（発行済みの既定は `Known(Working)`。未発行かつ未設定の dispatch は `Rejected`）。
  pub fn set_status(&mut self, dispatch: DispatchId, status: OrcaStatusSample) {
    self.statuses.insert(dispatch, status);
  }

  /// 意味上の起動回数（異なる冪等キーの数）。
  pub fn distinct_starts(&self) -> usize {
    self.issued.len()
  }

  /// 冪等キーに対して発行済みの dispatch。
  pub fn dispatch_for(&self, key: &IdempotencyKey) -> Option<&DispatchId> {
    self.issued.get(key)
  }

  /// 停止済みか。
  pub fn is_stopped(&self, dispatch: &DispatchId) -> bool {
    self.stopped.contains(dispatch)
  }

  /// 呼び出し記録。
  pub fn calls(&self) -> &[OrcaCall] {
    &self.calls
  }

  fn issue(&mut self, key: &IdempotencyKey) -> Result<DispatchId, PortError> {
    if let Some(existing) = self.issued.get(key) {
      return Ok(existing.clone());
    }
    self.next_dispatch = self.next_dispatch.saturating_add(1);
    let id = DispatchId::parse(&format!("ctx_fake_{:06}", self.next_dispatch))
      .map_err(|e| PortError::new(PortErrorKind::Malformed, &e.to_string()))?;
    self.issued.insert(key.clone(), id.clone());
    self.statuses.entry(id.clone()).or_insert(OrcaStatusSample::Known(OrcaWorkerStatus::Working));
    Ok(id)
  }

  fn is_issued(&self, dispatch: &DispatchId) -> bool {
    self.issued.values().any(|id| id == dispatch)
  }
}

fn unknown_dispatch(dispatch: &DispatchId) -> PortError {
  PortError::new(PortErrorKind::Rejected, &format!("unknown dispatch {dispatch}"))
}

impl OrcaPort for FakeOrca {
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict {
    self.calls.push(OrcaCall::Gate(repo.clone()));
    self.gates.get(repo).copied().unwrap_or(StartGateVerdict::Allowed)
  }

  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError> {
    self.calls.push(OrcaCall::RecordStart(repo.clone()));
    self.record_failures.pop_front().map_or(Ok(()), Err)
  }

  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError> {
    self.calls.push(OrcaCall::Start(Box::new(launch.clone())));
    match self.start_script.pop_front() {
      | Some(StartScript::Fail(error)) => Err(error),
      | Some(StartScript::AcceptThenLose) => {
        self.issue(&launch.idempotency_key)?;
        Err(PortError::new(PortErrorKind::StartUnconfirmed, "worker-start response lost"))
      },
      | None => self.issue(&launch.idempotency_key),
    }
  }

  fn lookup_worker(
    &mut self,
    key: &IdempotencyKey,
    _run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<crate::WorkerLookup, PortError> {
    if stop() {
      return Ok(crate::WorkerLookup::Interrupted);
    }
    if self.lookup_unavailable {
      return Err(PortError::new(PortErrorKind::Unavailable, "worker list unavailable"));
    }
    if let Some(error) = self.lookup_failures.remove(key) {
      return Err(error);
    }
    Ok(self.issued.get(key).cloned().map_or(crate::WorkerLookup::Absent, crate::WorkerLookup::Found))
  }

  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError> {
    self.calls.push(OrcaCall::Stop(dispatch.clone()));
    if let Some(error) = self.stop_failures.pop_front() {
      return Err(error);
    }
    if !self.is_issued(dispatch) {
      return Err(unknown_dispatch(dispatch));
    }
    self.stopped.insert(dispatch.clone());
    Ok(())
  }
}

impl OrcaStatusPort for FakeOrca {
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError> {
    self.calls.push(OrcaCall::Status(dispatch.clone()));
    if let Some(error) = self.status_failures.pop_front() {
      return Err(error);
    }
    self.statuses.get(dispatch).copied().ok_or_else(|| unknown_dispatch(dispatch))
  }
}

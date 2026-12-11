//! 割当の 1 巡（§4.6）と起動前ゲートの 2 相処理（§4.3）。

use worksteal_domain::{RepoPool, TimestampSecs, WorkerSlotState};

use super::assignment::Assignment;
use super::pending_assignments::InspectionSlot;
use super::{CommitSink, GateInput, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::{OutboxPayload, RepoId, StartGateVerdict, WorkerId};

impl<S: CommitSink> RuntimeCore<S> {
  /// 設定の記述順に全プールを 1 巡する。ゲート対象のプールは判定を要求し、それ以外は空きスロットの順に
  /// 1 本割当を繰り返す（`schedule_and_steal` と同じ順序。割当ごとに作業ツリー検査と Q13 の行を挟める）。
  pub(super) fn schedule_round(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let fresh_since = self.fresh_since(now);
    self.pending.drop_stale_inspections(fresh_since);
    for repo in self.configured_repos() {
      if out.fatal.is_some() {
        return;
      }
      if self.is_gated(&repo) {
        self.gated_round(&repo, now, out);
      } else {
        self.open_round(&repo, now, out);
      }
    }
  }

  /// 外部判定の結果を受け取る。ゲートの許可はこの入力の中で 1 本割当 1 回に消費する。
  pub(super) fn on_gate(&mut self, input: GateInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | GateInput::StartGateChecked { repo, seq, verdict } => {
        let Some(inquiry) = self.pending.take_gate(&repo, seq) else { return };
        if verdict != StartGateVerdict::Allowed || self.is_stale(inquiry.at, now) || self.gated_launch_open() {
          return;
        }
        if let Some(worker) = self.idle_workers(&repo).into_iter().next() {
          self.assign_one(&repo, &worker, now, out);
        }
      },
      | GateInput::WorktreeInspected { repo, task, result } => {
        if self.pending.is_inspection_requested(&repo, &task) {
          let at = result.as_ref().map_or(now, |inspection| inspection.inspected_at.min(now));
          self.pending.set_inspection(&repo, &task, InspectionSlot::Done { at, result });
        }
      },
    }
  }

  fn open_round(&mut self, repo: &RepoId, now: TimestampSecs, out: &mut RuntimeOutputs) {
    for worker in self.idle_workers(repo) {
      if out.fatal.is_some() || !self.has_capacity(repo) {
        return;
      }
      if matches!(
        self.assign_one(repo, &worker, now, out),
        Assignment::Parked | Assignment::Failed(_) | Assignment::Aborted
      ) {
        return;
      }
    }
  }

  /// 判定の問い合わせ中なら待つ（`tick_interval_sec` を過ぎた問い合わせは捨てて次の巡で問い直す）。
  /// `claude-start-gate` の間隔は全体で数えるので、どこかのプールで問い合わせ中か、ゲート対象の起動命令が
  /// 未完了（`Pending`・`InFlight`・`FailedRetry`）の間は問い合わせない（起動の記録が済むまで 1 本ずつ）。
  /// dry-run は外部判定を持たないので、許可された場合の割当を 1 本だけ計画する。
  fn gated_round(&mut self, repo: &RepoId, now: TimestampSecs, out: &mut RuntimeOutputs) {
    if let Some(inquiry) = self.pending.gate(repo) {
      if self.is_stale(inquiry.at, now) {
        self.pending.clear_gate(repo);
      }
      return;
    }
    if self.pending.any_gate() || self.gated_launch_open() {
      return;
    }
    let Some(worker) = self.idle_workers(repo).into_iter().next() else { return };
    if !self.has_capacity(repo) || !self.pool(repo).is_some_and(|pool| pool.tasks.iter().any(|t| t.is_schedulable())) {
      return;
    }
    if S::EMITS_REQUESTS {
      let seq = self.pending.request_gate(repo, now);
      out.requests.push(PortRequest::CheckStartGate { repo: repo.clone(), seq });
    } else {
      self.assign_one(repo, &worker, now, out);
    }
  }

  fn is_stale(&self, requested_at: TimestampSecs, now: TimestampSecs) -> bool {
    requested_at.get() < self.fresh_since(now)
  }

  /// 外部判定の結果を使える最も古い時刻（`now - tick_interval_sec`）。
  pub(super) fn fresh_since(&self, now: TimestampSecs) -> u64 {
    now.get().saturating_sub(self.config.current().daemon().tick_interval_sec.get())
  }

  /// `record_start` を伴う起動命令（ゲート対象）が未完了で残っているか。
  fn gated_launch_open(&self) -> bool {
    self.outbox.rows().iter().any(|row| matches!(&row.payload, OutboxPayload::Launch(order) if order.record_start))
  }

  pub(super) fn pool(&self, repo: &RepoId) -> Option<&RepoPool> {
    let scheduler = self.gateway.scheduler();
    let index = scheduler.find_pool_index(self.gateway.interns().repo_key(repo)?)?;
    scheduler.pools.get(index)
  }

  /// `Idle` のスロットのワーカー（スロットの並び順）。
  pub(super) fn idle_workers(&self, repo: &RepoId) -> Vec<WorkerId> {
    let Some(pool) = self.pool(repo) else { return Vec::new() };
    pool
      .slots
      .iter()
      .filter(|slot| slot.state == WorkerSlotState::Idle)
      .filter_map(|slot| self.gateway.interns().worker_id(slot.worker_key).cloned())
      .collect()
  }

  fn has_capacity(&self, repo: &RepoId) -> bool {
    self.pool(repo).is_some_and(|pool| pool.busy_count() < pool.max_workers.as_usize())
  }
}

//! 割当の 1 巡（§4.6）と起動前ゲートの 2 相処理（§4.3）。

use worksteal_domain::{RepoPool, TimestampSecs, WorkerSlotState};

use super::assignment::Assignment;
use super::metric_tally::{Series, gate_denial_reason};
use super::pending_assignments::{InspectionSlot, RecheckedHandover};
use super::{CommitSink, GateInput, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::{OutboxPayload, RepoId, StartGateVerdict, WorkerId};

impl<S: CommitSink> RuntimeCore<S> {
  /// 設定の記述順に全プールを 1 巡する。ゲート対象のプールは判定を要求し、それ以外は空きスロットの順に
  /// 1 本割当を繰り返す（`schedule_and_steal` と同じ順序。割当ごとに作業ツリー検査と Q13 の行を挟める）。
  pub(super) fn schedule_round(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    self.prune_gates(now);
    self.pending.drop_stale_inspections(self.inspection_fresh_since(now));
    for repo in self.configured_repos() {
      if out.fatal.is_some() {
        return;
      }
      if self.is_gated(&repo) {
        self.gated_round(&repo, now, None, out);
      } else {
        self.open_round(&repo, now, out);
      }
    }
  }

  /// 外部判定の結果を受け取る。ゲートの許可はこの入力の中で 1 本割当 1 回に消費する。
  pub(super) fn on_gate(&mut self, input: GateInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | GateInput::StartGateChecked { repo, seq, verdict } => {
        self.on_start_gate(&repo, seq, verdict, now, out);
      },
      | GateInput::WorktreeInspected { repo, task, seq, worktree, result } => {
        let fresh_since = self.inspection_fresh_since(now);
        if !self.pending.matches_inspection(&repo, &task, seq, &worktree)
          || result.as_ref().is_ok_and(|inspection| inspection.inspected_at.get() < fresh_since)
        {
          return;
        }
        // 現行要求の検査失敗は、応答が期限を過ぎても引き継ぎ不能として扱う。
        match self
          .pending
          .take_inspection(&repo, &task)
          .filter(|slot| result.is_err() || slot.at().get() >= fresh_since)
        {
          | Some(InspectionSlot::Confirming { at, worker, prior, .. }) => {
            let at = result.as_ref().map_or(at, |inspection| at.min(inspection.inspected_at));
            let handover = RecheckedHandover { at, worker, prior, result };
            self.confirm_handover(handover, self.is_gated(&repo), now, out);
          },
          | Some(InspectionSlot::Requested { prior, .. }) => {
            let at = result.as_ref().map_or(now, |inspection| inspection.inspected_at.min(now));
            self.pending.set_inspection(&repo, &task, InspectionSlot::Done { at, result, prior });
          },
          | Some(done) => self.pending.set_inspection(&repo, &task, done),
          | None => {},
        }
      },
    }
  }

  fn on_start_gate(
    &mut self,
    repo: &RepoId,
    seq: u64,
    verdict: StartGateVerdict,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let Some(inquiry) = self.pending.take_gate(repo, seq) else { return };
    if let StartGateVerdict::Denied(denial) = verdict
      && self.settings(repo).is_some()
    {
      self.tally.bump(Series::GateDenial, repo, gate_denial_reason(denial));
    }
    if !self.is_gated(repo)
      || verdict != StartGateVerdict::Allowed
      || self.is_stale(inquiry.at, now)
      || self.gated_launch_open()
    {
      return;
    }
    let Some(worker) = self.idle_workers(repo).into_iter().next() else { return };
    if let Some(handover) = inquiry.handover {
      if handover.worker == worker && handover.at.get() >= self.inspection_fresh_since(now) {
        self.confirm_handover(handover, false, now, out);
      }
    } else {
      self.assign_one(repo, &worker, now, out);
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

  /// `claude-start-gate` の間隔は全体で数えるので、どこかのプールで問い合わせ中か、ゲート対象の起動命令が
  /// 未完了（`Pending`・`InFlight`・`FailedRetry`）の間は問い合わせない（起動の記録が済むまで 1 本ずつ）。
  /// 一時停止中のプールは許可を受けても割り当てられないので、問い合わせ枠を取らない。
  /// dry-run は外部判定を持たないので、許可された場合の割当を 1 本だけ計画する。
  pub(super) fn gated_round(
    &mut self,
    repo: &RepoId,
    now: TimestampSecs,
    handover: Option<RecheckedHandover>,
    out: &mut RuntimeOutputs,
  ) {
    if self.pending.any_gate() || self.gated_launch_open() || !self.can_start(repo) {
      return;
    }
    let Some(worker) = self.idle_workers(repo).into_iter().next() else { return };
    if S::EMITS_REQUESTS {
      let seq = self.pending.request_gate(repo, now, handover);
      Self::request(out, PortRequest::CheckStartGate { repo: repo.clone(), seq });
    } else {
      self.assign_one(repo, &worker, now, out);
    }
  }

  /// `tick_interval_sec` を過ぎた問い合わせと、ゲート対象でなくなった（設定から外れた）プールの問い合わせを捨てる。
  /// 捨てたプールの巡回は来ないことがあるので、巡の頭と再読込の確定後に全プールまとめて行う。
  pub(super) fn prune_gates(&mut self, now: TimestampSecs) {
    let fresh_since = self.fresh_since(now);
    let gated: Vec<RepoId> = self.configured_repos().into_iter().filter(|repo| self.is_gated(repo)).collect();
    self.pending.retain_gates(|repo, inquiry| inquiry.at.get() >= fresh_since && gated.contains(repo));
  }

  fn is_stale(&self, requested_at: TimestampSecs, now: TimestampSecs) -> bool {
    requested_at.get() < self.fresh_since(now)
  }

  /// ゲートの判定を使える最も古い時刻（`now - tick_interval_sec`）。
  fn fresh_since(&self, now: TimestampSecs) -> u64 {
    now.get().saturating_sub(self.tick_interval())
  }

  /// 作業ツリー検査を使える最も古い時刻（`now - 2 * tick_interval_sec`）。検査を要求した巡と結果を消費する次の巡の
  /// 間隔が `tick_interval_sec` を少し超えても（常駐デーモンの巡回の遅れ）、結果が消費される前に古くならない。
  pub(super) fn inspection_fresh_since(&self, now: TimestampSecs) -> u64 {
    now.get().saturating_sub(self.tick_interval().saturating_mul(2))
  }

  fn tick_interval(&self) -> u64 {
    self.config.current().daemon().tick_interval_sec.get()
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

  /// 1 本割当（`ScheduleOne`）の前提：プールと全体が一時停止しておらず、空きと割り当てられるタスクがある。
  fn can_start(&self, repo: &RepoId) -> bool {
    !self.gateway.scheduler().global_paused
      && self.has_capacity(repo)
      && self.pool(repo).is_some_and(|pool| !pool.paused && pool.tasks.iter().any(|t| t.is_schedulable()))
  }
}

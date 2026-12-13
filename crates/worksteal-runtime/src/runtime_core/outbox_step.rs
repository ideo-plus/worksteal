//! Outbox の配送：配送前のフェンシング検査、`InFlight` の永続化、結果の記録、再起動時の復旧。

use serde_json::json;
use worksteal_domain::TimestampSecs;

use super::{CommitSink, DeliveryInput, InterruptState, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::LieutenantMessage;
use crate::outbox::dead_letter_key;
use crate::{
  AuditRecord, CommitBatch, DeliveryOutcome, DispatchId, DispatchRecord, LieutenantNotice, OutboxPayload, OutboxRecord,
  OutboxStatus, OutboxTransition, PortError, RetrySchedule, WorktreePath,
};

const LOCATED_STOP_FAILED: &str = "LocatedStopFailed";
const DISCLOSURE_HELD: &str = "DisclosureHeld";

impl<S: CommitSink> RuntimeCore<S> {
  /// 期限の来た行を配送へ出す。起動命令は有効リースの世代と照合し、違えば `Superseded` にする。
  /// 起動済みで起動の記録だけが残った命令は、リースと関係なく記録だけを出し直す（起動はし直さない）。
  /// `InFlight` を書いてから要求を出すので、要求の後に落ちても再起動で再配送される（最低 1 回）。
  pub(super) fn dispatch_due(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    if !S::EMITS_REQUESTS || self.settle_dead_lettered_handover(now, out) {
      return;
    }
    let mut batch = CommitBatch::default();
    let mut requests = Vec::new();
    let rows = self.outbox.rows();
    let mut launch_in_flight =
      rows.iter().any(|row| row.is_launch() && matches!(row.status, OutboxStatus::InFlight { .. }));
    for row in rows.iter().filter(|row| row.status.is_due(now)) {
      if self.launch_blocked(row, launch_in_flight) || self.disclosure_held(row) {
        continue;
      }
      match self.handover_ready(row, &mut batch) {
        | Ok(true) => {},
        | Ok(false) => continue,
        | Err(error) => {
          out.fatal = Some(super::FatalError::Store(error));
          return;
        },
      }
      if let Some(request) = self.plan_delivery(row.clone(), now, &mut batch) {
        launch_in_flight |= row.is_launch();
        requests.push(request);
      }
    }
    if self.record_side(batch, now, out) {
      for request in requests {
        self.release_delivery(request, out);
      }
    }
  }

  fn launch_blocked(&self, row: &OutboxRecord, launch_in_flight: bool) -> bool {
    row.is_launch()
      && !self.needs_receipt(row)
      && (launch_in_flight || self.previous_run_stops_open() || self.waits_for_prior_launch(row))
  }

  fn previous_run_stops_open(&self) -> bool {
    self
      .outbox
      .rows()
      .iter()
      .any(|row| matches!(&row.payload, OutboxPayload::Interrupt(order) if order.lookup_run.is_some()))
  }

  fn release_delivery(&mut self, request: PortRequest, out: &mut RuntimeOutputs) {
    if let PortRequest::Deliver { key, payload } = &request
      && matches!(**payload, OutboxPayload::Launch(_))
    {
      self.preparing_launch = Some((key.clone(), self.config.current().config_hash()));
    }
    Self::request(out, request);
  }

  fn handover_interrupt_key(&self, row: &OutboxRecord) -> Result<Option<crate::IdempotencyKey>, crate::StoreError> {
    let OutboxPayload::Launch(order) = &row.payload else { return Ok(None) };
    if self.needs_receipt(row) || !self.lease_matches(row) {
      return Ok(None);
    }
    let launch = &order.launch;
    let key = crate::outbox::handover_key(&row.repo, &launch.task, launch.epoch)
      .map_err(|e| crate::StoreError::Corrupt { column: "handover key", value: e.to_string() })?;
    let Some(pending) = self.outbox.get(&key) else { return Ok(None) };
    let OutboxPayload::Notice(message) = &pending.payload else { return Ok(None) };
    let LieutenantNotice::Handover { task, stale_epoch, .. } = &message.body else { return Ok(None) };
    let interrupt = crate::outbox::interrupt_key(&row.repo, task, *stale_epoch)
      .map_err(|e| crate::StoreError::Corrupt { column: "interrupt key", value: e.to_string() })?;
    Ok(Some(interrupt))
  }

  fn settle_dead_lettered_handover(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) -> bool {
    match self.find_dead_lettered_handover() {
      | Ok(Some((row, interrupt_key))) => {
        self.abort_handover_after_interrupt_dead_letter(&row, &interrupt_key, now, out);
        true
      },
      | Ok(None) => false,
      | Err(error) => {
        out.fatal = Some(super::FatalError::Store(error));
        true
      },
    }
  }

  fn find_dead_lettered_handover(&self) -> Result<Option<(OutboxRecord, crate::IdempotencyKey)>, crate::StoreError> {
    for row in self.outbox.rows() {
      if let Some(interrupt_key) = self.handover_interrupt_key(row)?
        && self.sink.interrupt_state(&interrupt_key)? == InterruptState::DeadLetter
      {
        return Ok(Some((row.clone(), interrupt_key)));
      }
    }
    Ok(None)
  }

  fn abort_handover_after_interrupt_dead_letter(
    &mut self,
    row: &OutboxRecord,
    interrupt_key: &crate::IdempotencyKey,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let mut batch = CommitBatch::default();
    let OutboxPayload::Launch(order) = &row.payload else { return };
    batch.transitions.push(transition(row, OutboxStatus::Superseded, row.attempts, Some("InterruptDeadLetter".into())));
    batch.audits.push(AuditRecord {
      event_type: "HandoverAbortedInterruptFailed",
      repo: Some(row.repo.clone()),
      task: row.task.clone(),
      epoch: Some(order.launch.epoch.get()),
      summary: json!({ "interrupt_key": interrupt_key.as_str() }),
    });
    if let Ok(key) = crate::outbox::handover_key(&row.repo, &order.launch.task, order.launch.epoch)
      && let Some(notice) = self.outbox.get(&key)
    {
      batch.transitions.push(transition(notice, OutboxStatus::Superseded, notice.attempts, None));
    }
    if self.lease_matches(row) {
      let command = crate::GatewayCommand::task(
        row.repo.clone(),
        crate::TaskCommand::Escalate {
          task: order.launch.task.to_key(),
          cause: worksteal_domain::ExternalEscalationCause::UnpushedDiffUnsafe,
        },
      );
      let prior = match &order.launch.worktree {
        | crate::WorktreeAssignment::Existing(path) => Some(path.clone()),
        | crate::WorktreeAssignment::NewChild(_) => None,
      };
      self.apply_command_with(command, batch, prior, now, out);
    } else {
      self.record_side(batch, now, out);
    }
    if out.fatal.is_none() {
      let slot = (row.repo.clone(), order.launch.task.clone());
      match self.sink.latest_owner(&row.repo, &order.launch.task) {
        | Ok(Some(owner)) => {
          self.dispatches.insert(slot, owner);
        },
        | Ok(None) => {
          self.dispatches.remove(&slot);
        },
        | Err(error) => out.fatal = Some(super::FatalError::Store(error)),
      }
    }
  }

  fn handover_ready(&self, row: &OutboxRecord, batch: &mut CommitBatch) -> Result<bool, crate::StoreError> {
    if let Some(interrupt_key) = self.handover_interrupt_key(row)? {
      return Ok(self.sink.interrupt_state(&interrupt_key)? == InterruptState::Delivered);
    }
    let OutboxPayload::Notice(message) = &row.payload else { return Ok(true) };
    let LieutenantNotice::Handover { task, new_epoch, .. } = &message.body else { return Ok(true) };
    if self.sink.launch_confirmed(&row.repo, task, *new_epoch)? {
      return Ok(true);
    }
    let pending = self.outbox.rows().iter().any(|launch| {
      launch.is_launch()
        && launch.repo == row.repo
        && launch.task.as_ref() == Some(task)
        && launch.epoch == Some(*new_epoch)
    });
    if !pending {
      batch.transitions.push(transition(row, OutboxStatus::Superseded, row.attempts, None));
    }
    Ok(false)
  }

  /// 元の作業ツリーを開示する通知を送れない状態か：保存した宛先が送信できない名前、またはそのリポジトリの現行の
  /// 宛先・経路が生成時と違う（リポジトリが無いを含む）。その間は送らず、試行も消費しない（別の宛先・経路へ
  /// 振り替えず、名前を補正せず、送達済みにもしない）。
  fn disclosure_held(&self, row: &OutboxRecord) -> bool {
    let OutboxPayload::Notice(message) = &row.payload else { return false };
    let Some(disclosure) = message.body.disclosure() else { return false };
    !crate::EscalationSettings::is_addressable_bot(&message.target_bot)
      || !self.settings(&row.repo).is_some_and(|settings| {
        settings.escalation.target_bot == message.target_bot && settings.escalation.channel == disclosure.channel
      })
  }

  pub(super) fn needs_receipt(&self, row: &OutboxRecord) -> bool {
    row.start_unconfirmed() || row.gate_pending() || self.launched_unrecorded(row)
  }

  fn waits_for_prior_launch(&self, row: &OutboxRecord) -> bool {
    let OutboxPayload::Launch(order) = &row.payload else { return false };
    let gated = order.record_start || self.is_gated(&row.repo);
    self.outbox.rows().iter().filter(|prior| self.needs_receipt(prior)).any(|prior| {
      !prior.direct_gate()
        || !self.launched_unrecorded(prior)
        || gated
        || (row.repo == prior.repo && row.task == prior.task)
    })
  }

  /// 1 行の配送を計画する。配送しない行（`Superseded` にした起動命令）は `None`。
  fn plan_delivery(&self, row: OutboxRecord, now: TimestampSecs, batch: &mut CommitBatch) -> Option<PortRequest> {
    if self.launched_unrecorded(&row) {
      let OutboxPayload::Launch(order) = &row.payload else { return None };
      let attempt = row.attempts;
      batch.transitions.push(transition(&row, OutboxStatus::InFlight { attempt }, attempt, None));
      return Some(PortRequest::RecordStart {
        key: row.key,
        repo: row.repo,
        orca_repo_id: order.launch.orca_repo_id.clone(),
      });
    }
    if row.gate_pending() {
      // 配送行が要求する世代の dispatch を読み戻せない間は再起動しない。
      return None;
    }
    if row.stop_unknown()
      && let OutboxPayload::Interrupt(order) = &row.payload
      && let Some(dispatch) = &order.dispatch
    {
      batch.transitions.push(transition(&row, OutboxStatus::InFlight { attempt: row.attempts }, row.attempts, None));
      return Some(PortRequest::CheckStopStatus { key: row.key, dispatch: dispatch.clone() });
    }
    if row.start_unconfirmed() {
      return self.plan_lookup(&row, batch);
    }
    if let OutboxPayload::Launch(order) = &row.payload
      && self.lease_matches(&row)
      && !self.permits_launch(order)
    {
      return None;
    }
    let attempt = row.attempts.saturating_add(1);
    if row.is_launch() && !self.lease_matches(&row) {
      batch.transitions.push(transition(&row, OutboxStatus::Superseded, row.attempts, None));
      batch.audits.extend(superseded_after_attempt(&row));
      return None;
    }
    let (attempt, code) = in_flight_attempt_and_code(&row, attempt);
    batch.transitions.push(transition(&row, OutboxStatus::InFlight { attempt }, attempt, code));
    if let OutboxPayload::Launch(order) = &row.payload {
      batch.dispatches.push(DispatchRecord {
        lookup_run: None,
        repo: row.repo.clone(),
        worker: order.launch.worker.clone(),
        epoch: order.launch.epoch,
        task: order.launch.task.clone(),
        dispatch: None,
        worktree: None,
        started_at: now,
      });
    }
    Some(PortRequest::Deliver { key: row.key, payload: Box::new(row.payload) })
  }

  fn plan_lookup(&self, row: &OutboxRecord, batch: &mut CommitBatch) -> Option<PortRequest> {
    let OutboxPayload::Launch(order) = &row.payload else { return None };
    let known = self.dispatches.get(&(row.repo.clone(), order.launch.task.clone()))?;
    let worktree = known.worktree.as_ref().filter(|_| known.epoch == order.launch.epoch)?.clone();
    batch.transitions.push(transition(row, OutboxStatus::InFlight { attempt: row.attempts }, row.attempts, None));
    Some(PortRequest::ReconcileStart {
      key: row.key.clone(),
      repo: row.repo.clone(),
      orca_repo_id: order.launch.orca_repo_id.clone(),
      worktree,
      record_start: order.record_start,
    })
  }

  /// ゲート対象の起動命令で、その世代の起動（dispatch）を記録済みか。起動の記録（`record_start`）だけが
  /// 失敗して再試行を待つ命令で、リースが外れても記録の義務は残る（`LaunchedUnrecorded` の後）。
  pub(super) fn launched_unrecorded(&self, row: &OutboxRecord) -> bool {
    let OutboxPayload::Launch(order) = &row.payload else { return false };
    order.record_start
      && self
        .dispatches
        .get(&(row.repo.clone(), order.launch.task.clone()))
        .is_some_and(|known| known.epoch == order.launch.epoch && known.dispatch.is_some())
  }

  /// 配送の結果を記録する。`InFlight` でない行への結果（重複・古い結果）は捨てる。
  pub(super) fn on_delivery(&mut self, input: DeliveryInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let Some(row) = self.outbox.get(&input.key).cloned() else { return };
    let OutboxStatus::InFlight { attempt } = row.status else { return };
    let attempt = settled_attempt(&row, attempt, &input.outcome);
    match input.outcome {
      | DeliveryOutcome::Prepared { worktree, permitted } => {
        self.authorize_prepared(&row, worktree, permitted, now, out);
      },
      | DeliveryOutcome::StopTargetLocated { dispatch } => {
        self.authorize_located_stop(&row, attempt, dispatch, now, out);
      },
      | DeliveryOutcome::StopUnknown { dispatch, .. } => {
        self.enter_stop_unknown(&row, attempt, dispatch, now, out);
      },
      | DeliveryOutcome::LocatedStopFailed { dispatch, .. } => {
        self.retry_located_stop(&row, attempt, dispatch, now, out);
      },
      | DeliveryOutcome::Failed(_) if row.last_error.as_deref() == Some(OutboxRecord::LOCATED_STOP_SEND_MARKER) => {
        if let OutboxPayload::Interrupt(order) = &row.payload
          && let Some(dispatch) = order.dispatch.clone()
        {
          self.retry_located_stop(&row, attempt, dispatch, now, out);
        }
      },
      | DeliveryOutcome::HandoverUnsafe(error) => self.reject_handover(&row, &error, now, out),
      | other => {
        let mut batch = CommitBatch::default();
        self.apply_delivery_outcome(&row, attempt, other, now, &mut batch);
        self.record_side(batch, now, out);
      },
    }
  }

  fn apply_delivery_outcome(
    &mut self,
    row: &OutboxRecord,
    attempt: u32,
    outcome: DeliveryOutcome,
    now: TimestampSecs,
    batch: &mut CommitBatch,
  ) {
    match outcome {
      | DeliveryOutcome::Launched { receipt, worktree } => {
        batch.transitions.push(transition(row, OutboxStatus::Delivered, attempt, None));
        batch.dispatches.extend(started(row, Some(receipt.into_id()), worktree, now));
      },
      | DeliveryOutcome::LaunchedUnrecorded { receipt, worktree, error } => {
        record_unrecorded_launch(row, attempt, receipt, worktree, &error, now, batch);
      },
      | DeliveryOutcome::Interrupted => {
        batch.transitions.push(rollback_interrupted(row, now));
      },
      | DeliveryOutcome::StartUnconfirmed(worktree) => {
        batch.dispatches.extend(started(row, None, worktree, now));
        batch.transitions.push(defer(row, attempt, now, Some(OutboxRecord::START_UNCONFIRMED.into())));
      },
      | DeliveryOutcome::StartStillUnconfirmed(error) => {
        batch.transitions.push(defer(row, attempt, now, None));
        if let Some(error) = error {
          batch.outbox.extend(self.held_notice_for(row, &error));
        }
      },
      | DeliveryOutcome::HandoverLookupFailed(error) | DeliveryOutcome::StartHeld(error) => {
        batch.transitions.push(retry_unresolved(row, attempt, now));
        batch.outbox.extend(self.held_notice_for(row, &error));
      },
      | DeliveryOutcome::StopStillUnknown { .. } => {
        batch.transitions.push(defer(row, row.attempts, now, Some(OutboxRecord::STOP_UNKNOWN.into())));
      },
      | DeliveryOutcome::Failed(error) if self.must_retry_delivery(row) => {
        batch.transitions.push(defer(row, attempt, now, None));
        batch.outbox.extend(self.held_notice_for(row, &error));
      },
      | DeliveryOutcome::Completed => {
        batch.transitions.push(transition(row, OutboxStatus::Delivered, attempt, None));
      },
      | DeliveryOutcome::Failed(error) => {
        self.fail_delivery(row, attempt, &error, now, batch);
      },
      | DeliveryOutcome::Prepared { .. }
      | DeliveryOutcome::StopTargetLocated { .. }
      | DeliveryOutcome::StopUnknown { .. }
      | DeliveryOutcome::LocatedStopFailed { .. }
      | DeliveryOutcome::HandoverUnsafe(_) => {},
    }
  }

  fn must_retry_delivery(&self, row: &OutboxRecord) -> bool {
    matches!(
      row.last_error.as_deref(),
      Some(LOCATED_STOP_FAILED | OutboxRecord::LOCATED_STOP_PENDING | OutboxRecord::LOCATED_STOP_SEND_MARKER)
    ) || row.stop_unknown()
      || self.launched_unrecorded(row)
      || matches!(&row.payload, OutboxPayload::Interrupt(order) if order.dispatch.is_none() || order.lookup_run.is_some())
  }

  fn held_notice_for(&self, row: &OutboxRecord, error: &PortError) -> Option<OutboxRecord> {
    let crate::PortErrorKind::LookupHeld(cause) = error.kind() else { return None };
    if cause == crate::LookupCause::Unavailable {
      return None;
    }
    let key = crate::IdempotencyKey::parse(&format!("lookup-held:{}:{}", cause.name(), row.key)).ok()?;
    let stop = matches!(row.payload, OutboxPayload::Interrupt(_));
    let body = LieutenantNotice::LookupHeld { held_key: row.key.clone(), task: row.task.clone(), stop, cause };
    self.delivery_notice(row, key, body)
  }

  fn authorize_located_stop(
    &mut self,
    row: &OutboxRecord,
    attempt: u32,
    dispatch: DispatchId,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let OutboxPayload::Interrupt(mut order) = row.payload.clone() else { return };
    order.dispatch = Some(dispatch.clone());
    let mut batch = CommitBatch::default();
    let mut mark =
      transition(row, OutboxStatus::InFlight { attempt }, attempt, Some(OutboxRecord::LOCATED_STOP_SEND_MARKER.into()));
    mark.located_dispatch = Some(dispatch);
    batch.transitions.push(mark);
    if self.record_side(batch, now, out) {
      Self::request(
        out,
        PortRequest::Deliver { key: row.key.clone(), payload: Box::new(OutboxPayload::Interrupt(order)) },
      );
    }
  }

  fn enter_stop_unknown(
    &mut self,
    row: &OutboxRecord,
    attempt: u32,
    dispatch: DispatchId,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let mut batch = CommitBatch::default();
    let mut retry = defer(row, attempt, now, Some(OutboxRecord::STOP_UNKNOWN.into()));
    retry.located_dispatch = Some(dispatch.clone());
    batch.transitions.push(retry);
    batch.audits.push(AuditRecord {
      event_type: "StopUnknownEntered",
      repo: Some(row.repo.clone()),
      task: row.task.clone(),
      epoch: row.epoch.map(|e| e.get()),
      summary: json!({"dispatch": dispatch.as_str()}),
    });
    if let Some(task) = row.task.clone() {
      let Ok(key) = crate::IdempotencyKey::parse(&format!("stop-unconfirmed:{}", row.key)) else {
        out.fatal = Some(super::FatalError::Inconsistent("invalid stop notification key".into()));
        return;
      };
      let body = LieutenantNotice::StopUnconfirmed { task, dispatch };
      if let Some(notification) = self.delivery_notice(row, key, body) {
        batch.outbox.push(notification);
      } else {
        batch.audits.push(AuditRecord {
          event_type: "InterruptTargetUnresolved",
          repo: Some(row.repo.clone()),
          task: row.task.clone(),
          epoch: row.epoch.map(|e| e.get()),
          summary: json!({"key": row.key.as_str()}),
        });
      }
    }
    self.record_side(batch, now, out);
  }
  fn retry_located_stop(
    &mut self,
    row: &OutboxRecord,
    attempt: u32,
    dispatch: DispatchId,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let mut batch = CommitBatch::default();
    let mut retry = defer(row, attempt, now, Some(LOCATED_STOP_FAILED.into()));
    retry.located_dispatch = Some(dispatch.clone());
    batch.transitions.push(retry);
    batch.audits.push(AuditRecord {
      event_type: "LocatedStopFailed",
      repo: Some(row.repo.clone()),
      task: row.task.clone(),
      epoch: row.epoch.map(|e| e.get()),
      summary: json!({"dispatch":dispatch.as_str()}),
    });
    if let Some(task) = row.task.clone() {
      let Ok(key) = crate::IdempotencyKey::parse(&format!("stop-retry-pending:{}", row.key)) else {
        out.fatal = Some(super::FatalError::Inconsistent("invalid stop notification key".into()));
        return;
      };
      let body = LieutenantNotice::StopRetryPending { task, dispatch };
      if let Some(notification) = self.delivery_notice(row, key, body) {
        batch.outbox.push(notification);
      } else {
        batch.audits.push(AuditRecord {
          event_type: "InterruptTargetUnresolved",
          repo: Some(row.repo.clone()),
          task: row.task.clone(),
          epoch: row.epoch.map(|e| e.get()),
          summary: json!({"key":row.key.as_str()}),
        });
      }
    }
    self.record_side(batch, now, out);
  }

  fn reject_handover(&mut self, row: &OutboxRecord, error: &PortError, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let mut batch = CommitBatch::default();
    let OutboxPayload::Launch(order) = &row.payload else { return };
    // この結果は元の Run の完全な一覧で配送印の不在を確認してから返る。
    let code = "HandoverRejectedBeforeStart";
    batch.transitions.push(transition(row, OutboxStatus::Superseded, row.attempts, Some(code.into())));
    batch.audits.push(AuditRecord {
      event_type: "WorktreeHandoverRejected",
      repo: Some(row.repo.clone()),
      task: row.task.clone(),
      epoch: Some(order.launch.epoch.get()),
      summary: json!({ "reason": error.detail() }),
    });
    if let Ok(key) = crate::outbox::handover_key(&row.repo, &order.launch.task, order.launch.epoch)
      && let Some(notice) = self.outbox.get(&key)
    {
      batch.transitions.push(transition(notice, OutboxStatus::Superseded, notice.attempts, None));
    }
    if self.lease_matches(row) {
      let command = crate::GatewayCommand::task(
        row.repo.clone(),
        crate::TaskCommand::Escalate {
          task: order.launch.task.to_key(),
          cause: worksteal_domain::ExternalEscalationCause::UnpushedDiffUnsafe,
        },
      );
      let prior = match &order.launch.worktree {
        | crate::WorktreeAssignment::Existing(path) => Some(path.clone()),
        | crate::WorktreeAssignment::NewChild(_) => None,
      };
      self.apply_command_with(command, batch, prior, now, out);
    } else {
      self.record_side(batch, now, out);
    }
    if out.fatal.is_none() {
      let slot = (row.repo.clone(), order.launch.task.clone());
      match self.sink.latest_owner(&row.repo, &order.launch.task) {
        | Ok(Some(owner)) => {
          self.dispatches.insert(slot, owner);
        },
        | Ok(None) => {
          self.dispatches.remove(&slot);
        },
        | Err(error) => out.fatal = Some(super::FatalError::Store(error)),
      }
    }
  }

  fn authorize_prepared(
    &mut self,
    row: &OutboxRecord,
    worktree: WorktreePath,
    permitted: bool,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let attempt = row.attempts;
    let mut batch = CommitBatch::default();
    let OutboxPayload::Launch(order) = &row.payload else { return };
    if self.needs_receipt(row) {
      return;
    }
    let same_config = self
      .preparing_launch
      .take()
      .is_some_and(|(key, config)| key == row.key && config == self.config.current().config_hash());
    if !self.dispatch_held && permitted && same_config && self.lease_matches(row) && self.permits_launch(order) {
      batch.dispatches.extend(started(row, None, worktree.clone(), now));
      batch.transitions.push(transition(row, row.status, attempt, Some(OutboxRecord::SEND_MARKER.into())));
      if self.record_side(batch, now, out) {
        Self::request(out, PortRequest::StartPrepared { order: Box::new(order.clone()), worktree });
      }
      return;
    }
    batch.transitions.push(defer(row, attempt, now, Some("LaunchDenied".into())));
    self.record_side(batch, now, out);
  }

  /// 失敗を再試行の予定か `DeadLetter` にする（`Notice` 以外をあきらめたら通知を 1 通積む）。
  /// 開示付き通知は打ち切らない：再試行の予定は従来どおり（バックオフで試行を消費する）だが、`DeadLetter` に
  /// なる失敗（`Rejected`・`Malformed` など宛先不明を否定できない失敗、または上限に達した一時エラー）は、
  /// 試行を戻して保留する。
  fn fail_delivery(
    &mut self,
    row: &OutboxRecord,
    attempt: u32,
    error: &PortError,
    now: TimestampSecs,
    batch: &mut CommitBatch,
  ) {
    let (retry, code) = if row.is_launch() && !row.start_unconfirmed() {
      let previous = row
        .last_error
        .as_deref()
        .and_then(|s| s.strip_prefix("PreparationFailed:"))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
      let failures = previous.saturating_add(1);
      (failures, format!("PreparationFailed:{failures}"))
    } else {
      (attempt, format!("{:?}", error.kind()))
    };
    let status = match RetrySchedule::after_failure(retry, error, now) {
      | OutboxStatus::FailedRetry { next_at, .. } => OutboxStatus::FailedRetry { attempt, next_at },
      | status => status,
    };
    if status == OutboxStatus::DeadLetter && row.discloses_worktree() {
      batch.transitions.push(hold_disclosure(row, attempt, now));
      return;
    }
    let code = if status == OutboxStatus::DeadLetter
      && matches!(&row.payload, OutboxPayload::Notice(message) if message.reports_failed_interrupt())
    {
      "InterruptNotificationUnresolved".to_owned()
    } else {
      code
    };
    batch.transitions.push(transition(row, status, attempt, Some(code)));
    if status == OutboxStatus::DeadLetter {
      self.counters.outbox_dead_letters = self.counters.outbox_dead_letters.saturating_add(1);
      if let Some(notification) = self.dead_letter_notice(row, error.detail()) {
        batch.outbox.push(notification);
      } else if matches!(&row.payload, OutboxPayload::Interrupt(_)) {
        batch.audits.push(AuditRecord {
          event_type: "InterruptTargetUnresolved",
          repo: Some(row.repo.clone()),
          task: row.task.clone(),
          epoch: row.epoch.map(|e| e.get()),
          summary: json!({ "key": row.key.as_str() }),
        });
        if let Some(transition) = batch.transitions.last_mut() {
          transition.last_error = Some("InterruptTargetUnresolved".into());
        }
      }
    }
  }

  /// 再起動の直後：配送中だった行を `FailedRetry(next_at = now)` に戻す（直後の配送で出し直す）。
  /// 既知 dispatch への `worker-stop` 送信開始後にクラッシュした行は、`worker-stop` を再送せず
  /// `STOP_UNKNOWN`（`worker-show` 監視＋1 回通知）へ切り替える。
  pub(super) fn recover_in_flight(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let mut batch = CommitBatch::default();
    for row in self.outbox.rows() {
      match row.status {
        | OutboxStatus::InFlight { attempt } if row.stop_send_in_flight() => {
          self.recover_stop_send_in_flight(row, attempt, now, &mut batch);
        },
        | OutboxStatus::InFlight { attempt } => {
          batch.transitions.push(transition(row, OutboxStatus::FailedRetry { attempt, next_at: now }, attempt, None));
        },
        | OutboxStatus::FailedRetry { attempt, .. } if row.start_unconfirmed() => {
          batch.transitions.push(transition(row, OutboxStatus::FailedRetry { attempt, next_at: now }, attempt, None));
        },
        | _ => {},
      }
    }
    self.record_side(batch, now, out);
  }

  fn recover_stop_send_in_flight(&self, row: &OutboxRecord, attempt: u32, now: TimestampSecs, batch: &mut CommitBatch) {
    let OutboxPayload::Interrupt(order) = &row.payload else { return };
    let Some(dispatch) = order.dispatch.clone() else { return };
    batch.transitions.push(transition(
      row,
      OutboxStatus::FailedRetry { attempt, next_at: now },
      attempt,
      Some(OutboxRecord::STOP_UNKNOWN.into()),
    ));
    batch.audits.push(AuditRecord {
      event_type: "StopUnknownEntered",
      repo: Some(row.repo.clone()),
      task: row.task.clone(),
      epoch: row.epoch.map(|e| e.get()),
      summary: json!({"dispatch": dispatch.as_str(), "recovered_from_crash": true}),
    });
    if let Some(task) = row.task.clone()
      && let Ok(key) = crate::IdempotencyKey::parse(&format!("stop-unconfirmed:{}", row.key))
      && let Some(notification) = self.delivery_notice(row, key, LieutenantNotice::StopUnconfirmed { task, dispatch })
    {
      batch.outbox.push(notification);
    }
  }

  /// `Notice` 以外の行をあきらめたときだけ、担当 Orca Bot へ 1 通知らせる（`Notice` の死は連鎖させない）。
  fn dead_letter_notice(&self, row: &OutboxRecord, detail: &str) -> Option<OutboxRecord> {
    if row.is_notice() {
      return None;
    }
    let key = dead_letter_key(&row.key).ok()?;
    let body = LieutenantNotice::DeliveryAbandoned {
      abandoned_key: row.key.clone(),
      task: row.task.clone(),
      detail: detail.to_string(),
    };
    self.delivery_notice(row, key, body)
  }

  fn delivery_notice(
    &self,
    row: &OutboxRecord,
    key: crate::IdempotencyKey,
    body: LieutenantNotice,
  ) -> Option<OutboxRecord> {
    let (target_bot, channel) = match &row.payload {
      | OutboxPayload::Interrupt(order) => match (&order.target_bot, order.channel) {
        | (Some(bot), Some(route)) => (bot, Some(route)),
        | (None, _) => {
          (self.config.current().daemon().operations_bot.as_ref()?, Some(crate::EscalationChannel::OrcaMail))
        },
        | _ => return None,
      },
      | _ => (&self.settings(&row.repo)?.escalation.target_bot, None),
    };
    let message = LieutenantMessage {
      channel,
      idempotency_key: key.clone(),
      repo: row.repo.clone(),
      target_bot: target_bot.clone(),
      body,
    };
    Some(OutboxRecord::pending(key, row.repo.clone(), OutboxPayload::Notice(message)))
  }

  fn permits_launch(&self, order: &crate::LaunchOrder) -> bool {
    let launch = &order.launch;
    let Some(settings) = self.settings(&launch.repo) else { return false };
    let scheduler = self.gateway.scheduler();
    let limits = self.config.current().global_limits();
    let current_budget = worksteal_domain::GlobalHostBudget {
      max_kern_num_files_permille: limits.max_kern_num_files_ratio,
      max_lean_builds: u16::from(limits.max_concurrent_lean_builds),
      max_apalache_runs: u16::from(limits.max_concurrent_apalache_runs),
      ..scheduler.host_budget
    };
    !scheduler.global_paused
      && scheduler.host_budget.allows_dispatch()
      && current_budget.allows_dispatch()
      && self.pool(&launch.repo).is_some_and(|pool| {
        !pool.paused && pool.tasks.iter().any(|task| task.key == launch.task.to_key() && !task.is_excluded())
      })
      && settings.orca_repo_id == launch.orca_repo_id
      && order.agent.as_ref().is_some_and(|agent| settings.allowed_agents.iter().any(|allowed| allowed == agent))
      && settings.allowed_models.iter().any(|m| m == launch.model.as_str())
      && !settings.forbidden_models.iter().any(|m| m.matches(launch.model.as_str()))
      && order.record_start == self.is_gated(&launch.repo)
  }

  /// 起動命令の世代が、そのタスクの有効リースの世代と一致するか。
  fn lease_matches(&self, row: &OutboxRecord) -> bool {
    let (Some(task), Some(epoch)) = (&row.task, row.epoch) else { return false };
    let Some(repo_key) = self.gateway.interns().repo_key(&row.repo) else { return false };
    let scheduler = self.gateway.scheduler();
    let Some(index) = scheduler.find_pool_index(repo_key) else { return false };
    let task_key = task.to_key();
    scheduler.pools[index]
      .tasks
      .iter()
      .find(|t| t.key == task_key)
      .and_then(|t| t.active_lease)
      .is_some_and(|lease| lease.epoch == epoch && matches!(&row.payload, OutboxPayload::Launch(order) if self.gateway.interns().worker_key(&order.launch.worker) == Some(lease.worker_key)))
  }
}

fn rollback_interrupted(row: &OutboxRecord, now: TimestampSecs) -> OutboxTransition {
  if row.stop_send_in_flight() {
    let restored = if row.last_error.as_deref() == Some(OutboxRecord::LOCATED_STOP_SEND_MARKER) {
      OutboxRecord::LOCATED_STOP_PENDING
    } else {
      "StoppedBeforeStop"
    };
    let used = row.attempts.saturating_sub(1);
    return transition(row, OutboxStatus::FailedRetry { attempt: used, next_at: now }, used, Some(restored.into()));
  }
  let code = (row.last_error.as_deref() == Some(OutboxRecord::SEND_MARKER)).then(|| "StoppedBeforeStart".into());
  transition(row, OutboxStatus::FailedRetry { attempt: row.attempts, next_at: now }, row.attempts, code)
}

fn in_flight_attempt_and_code(row: &OutboxRecord, attempt: u32) -> (u32, Option<String>) {
  if row.is_launch() {
    let code = row
      .last_error
      .as_ref()
      .filter(|code| code.starts_with("PreparationFailed:"))
      .cloned()
      .unwrap_or_else(|| OutboxRecord::PREPARING.into());
    return (row.attempts, Some(code));
  }
  if matches!(&row.payload, OutboxPayload::Interrupt(order) if order.dispatch.is_some()) {
    let marker = if matches!(
      row.last_error.as_deref(),
      Some(LOCATED_STOP_FAILED | OutboxRecord::LOCATED_STOP_PENDING | OutboxRecord::LOCATED_STOP_SEND_MARKER)
    ) {
      OutboxRecord::LOCATED_STOP_SEND_MARKER
    } else {
      OutboxRecord::STOP_SEND_MARKER
    };
    return (attempt, Some(marker.into()));
  }
  (attempt, None)
}

fn settled_attempt(row: &OutboxRecord, attempt: u32, outcome: &DeliveryOutcome) -> u32 {
  if row.last_error.as_deref() == Some(OutboxRecord::SEND_MARKER)
    && !matches!(outcome, DeliveryOutcome::StartStillUnconfirmed(_) | DeliveryOutcome::Prepared { .. })
  {
    attempt.saturating_add(1)
  } else {
    attempt
  }
}

/// 起動した dispatch と作業ツリーの記録（`Launch` の行だけ）。
fn started(
  row: &OutboxRecord,
  dispatch: Option<DispatchId>,
  worktree: WorktreePath,
  now: TimestampSecs,
) -> Option<DispatchRecord> {
  let OutboxPayload::Launch(order) = &row.payload else { return None };
  Some(DispatchRecord {
    lookup_run: None,
    repo: row.repo.clone(),
    worker: order.launch.worker.clone(),
    epoch: order.launch.epoch,
    task: order.launch.task.clone(),
    dispatch,
    worktree: Some(worktree),
    started_at: now,
  })
}

/// 打ち切りになる失敗を受けた開示付き通知：試行を戻し、`MAX_BACKOFF_SECS` 後に同じ行（同じキー・宛先・経路）を
/// 送り直す。打ち切り（`DeadLetter`）にも送達済みにもしない。
fn hold_disclosure(row: &OutboxRecord, attempt: u32, now: TimestampSecs) -> OutboxTransition {
  let held = attempt.saturating_sub(1);
  let next_at = TimestampSecs::new(now.get().saturating_add(RetrySchedule::MAX_BACKOFF_SECS));
  transition(row, OutboxStatus::FailedRetry { attempt: held, next_at }, held, Some(DISCLOSURE_HELD.into()))
}

fn record_unrecorded_launch(
  row: &OutboxRecord,
  attempt: u32,
  receipt: crate::StartReceipt,
  worktree: WorktreePath,
  error: &PortError,
  now: TimestampSecs,
  batch: &mut CommitBatch,
) {
  let code = match &receipt {
    | crate::StartReceipt::Direct(_) => OutboxRecord::DIRECT_GATE,
    | crate::StartReceipt::Located(_) | crate::StartReceipt::LocatedAtStop(_) => OutboxRecord::LOCATED_GATE,
  };
  let dispatch = receipt.into_id();
  batch.dispatches.extend(started(row, Some(dispatch.clone()), worktree, now));
  batch.audits.push(AuditRecord {
    event_type: "GateRecordStartFailed",
    repo: Some(row.repo.clone()),
    task: row.task.clone(),
    epoch: row.epoch.map(|epoch| epoch.get()),
    summary: json!({ "key": row.key.as_str(), "dispatch": dispatch.as_str(), "kind": format!("{:?}", error.kind()) }),
  });
  batch.transitions.push(defer(row, attempt, now, Some(code.into())));
}

fn retry_unresolved(row: &OutboxRecord, attempt: u32, now: TimestampSecs) -> OutboxTransition {
  let next_at = TimestampSecs::new(now.get().saturating_add(RetrySchedule::MAX_BACKOFF_SECS));
  transition(row, OutboxStatus::FailedRetry { attempt, next_at }, attempt, None)
}

fn defer(row: &OutboxRecord, attempt: u32, now: TimestampSecs, code: Option<String>) -> OutboxTransition {
  let delay = RetrySchedule::backoff_secs(attempt, crate::PortErrorKind::Unavailable);
  let next_at = TimestampSecs::new(now.get().saturating_add(delay));
  transition(row, OutboxStatus::FailedRetry { attempt, next_at }, attempt, code)
}

fn transition(row: &OutboxRecord, status: OutboxStatus, attempts: u32, last_error: Option<String>) -> OutboxTransition {
  OutboxTransition { located_dispatch: None, key: row.key.clone(), status, attempts, last_error }
}

/// 一度でも配送に出した起動命令を `Superseded` にするときの監査行。応答を失った配送で Orca が起動していれば、
/// 核はその dispatch を知らないので中断を出せない。運用者が残ったワーカーを探せるよう、キーと試行回数を残す。
pub(super) fn superseded_after_attempt(row: &OutboxRecord) -> Option<AuditRecord> {
  (row.is_launch() && row.attempts >= 1).then(|| AuditRecord {
    event_type: "LaunchSupersededAfterAttempt",
    repo: Some(row.repo.clone()),
    task: row.task.clone(),
    epoch: row.epoch.map(|epoch| epoch.get()),
    summary: json!({ "key": row.key.as_str(), "attempts": row.attempts }),
  })
}

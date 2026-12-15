//! 確定の手順：永続化 → メモリの差し替え → Outbox の写しの更新。拒否は監査行だけを書く。

use serde_json::json;
use worksteal_domain::{TimestampSecs, TransitionOutcome};

use super::outbox_rendering::RenderHints;
use super::outbox_step::superseded_after_attempt;
use super::{CommitSink, ControlReply, FatalError, RuntimeCore, RuntimeOutputs};
use crate::{
  AuditRecord, CommitBatch, DispatchRecord, GatewayCommand, GatewayError, IdempotencyKey, OutboxRecord, OutboxStatus,
  OutboxTransition, PreparedStep, RepoId, TaskUlid, WorktreePath,
};

impl<S: CommitSink> RuntimeCore<S> {
  /// コマンドを準備し、ドメインの効果を Outbox 行にして確定する。拒否なら監査して `None`。
  pub(super) fn apply_command(
    &mut self,
    command: GatewayCommand,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Option<TransitionOutcome> {
    self.apply_command_with(command, CommitBatch::default(), None, now, out)
  }

  /// `apply_command` に Shell 側の行を添える。拒否のときも添えた行（Webhook の処理済み記録など）は書く。
  /// `unsafe_tree` は引き継げない未 push 差分の元の作業ツリー（`UnpushedDiffUnsafe` の通知に載せる）。
  pub(super) fn apply_command_with(
    &mut self,
    command: GatewayCommand,
    extra: CommitBatch,
    unsafe_tree: Option<WorktreePath>,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Option<TransitionOutcome> {
    match self.gateway.prepare(command, now) {
      | Ok(step) => {
        let hints = RenderHints { unsafe_tree, ..RenderHints::default() };
        let rows = self.render_effects(&step, hints, out)?;
        let mut batch = extra;
        batch.outbox.splice(0..0, rows);
        self.commit_step(step, batch, out)
      },
      | Err(error) => {
        self.reject_command(extra, error, now, out);
        None
      },
    }
  }

  /// `apply_command_with` と同じ準備をして、確定を計画として書くだけでメモリに取り込まない（計画の核の割当の判定）。
  /// 書けたら真。拒否は監査して偽。
  pub(super) fn plan_command_with(
    &mut self,
    command: GatewayCommand,
    extra: CommitBatch,
    unsafe_tree: Option<WorktreePath>,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> bool {
    match self.gateway.prepare(command, now) {
      | Ok(step) => {
        let hints = RenderHints { unsafe_tree, ..RenderHints::default() };
        let Some(rows) = self.render_effects(&step, hints, out) else { return false };
        let mut batch = extra;
        batch.outbox.splice(0..0, rows);
        self.plan_step(step, &batch, out)
      },
      | Err(error) => {
        self.reject_command(extra, error, now, out);
        false
      },
    }
  }

  /// 準備済みのステップを計画として書くだけで、ゲートウェイにもメモリの写しにも取り込まない。失敗は `fatal`。
  pub(super) fn plan_step(&mut self, step: PreparedStep, batch: &CommitBatch, out: &mut RuntimeOutputs) -> bool {
    match self.sink.persist(step, batch) {
      | Ok(_) => true,
      | Err(error) => {
        out.fatal = Some(FatalError::Store(error));
        false
      },
    }
  }

  /// 拒否を監査行に残して `Rejected` で応答する。添えた行も書く。
  pub(super) fn reject_command(
    &mut self,
    mut extra: CommitBatch,
    error: GatewayError,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    extra.audits.push(rejection_audit(None, None, &error));
    self.record_side(extra, now, out);
    out.replies.push(ControlReply::Rejected(error));
  }

  /// 準備済みのステップと行の束を 1 トランザクションで書き、成功したときだけメモリを差し替える。
  pub(super) fn commit_step(
    &mut self,
    step: PreparedStep,
    mut batch: CommitBatch,
    out: &mut RuntimeOutputs,
  ) -> Option<TransitionOutcome> {
    if !S::EMITS_REQUESTS && step.next_epoch() != self.gateway.scheduler().next_epoch {
      out.fatal = Some(FatalError::Inconsistent("a planning core adopted an epoch outside the assignment path".into()));
      return None;
    }
    for row in self.removed_launches(&step) {
      batch.transitions.push(OutboxTransition {
        located_dispatch: None,
        key: row.key.clone(),
        status: OutboxStatus::Superseded,
        attempts: row.attempts,
        last_error: None,
      });
      batch.audits.extend(superseded_after_attempt(&row));
    }
    let repo = step.outcome_repo().and_then(|key| step.interns().repo_id(key).cloned());
    let events = step.events().to_vec();
    self.record_issue_transfers(&step, &mut batch);
    let receipt = match self.sink.persist(step, &batch) {
      | Ok(receipt) => receipt,
      | Err(error) => {
        out.fatal = Some(FatalError::Store(error));
        return None;
      },
    };
    match self.gateway.commit(receipt.step) {
      | Ok(outcome) => {
        self.absorb(batch, &receipt.skipped);
        if let Some(repo) = repo.filter(|repo| self.settings(repo).is_some()) {
          let samples = &self.samples;
          let sample_of = |worker: &crate::WorkerId| {
            samples.iter().rev().find(|((r, w, _), _)| r == &repo && w == worker).map(|(_, sample)| *sample)
          };
          self.tally.absorb_events(&repo, &events, self.gateway.interns(), sample_of);
        }
        Some(outcome)
      },
      | Err(error) => {
        out.fatal = Some(FatalError::Gateway(error));
        None
      },
    }
  }

  /// ドメインの差分を伴わない行の束を書く。失敗は `fatal`。
  pub(super) fn record_side(&mut self, batch: CommitBatch, now: TimestampSecs, out: &mut RuntimeOutputs) -> bool {
    if batch.is_empty() {
      return true;
    }
    match self.sink.persist_side(&batch, now) {
      | Ok(skipped) => {
        self.absorb(batch, &skipped);
        true
      },
      | Err(error) => {
        out.fatal = Some(FatalError::Store(error));
        false
      },
    }
  }

  /// 確定した行の束をメモリの写しへ反映する。
  fn absorb(&mut self, batch: CommitBatch, skipped: &[IdempotencyKey]) {
    for row in batch.outbox {
      if !skipped.contains(&row.key) {
        self.outbox.insert(row);
      }
    }
    for transition in &batch.transitions {
      self.outbox.apply(transition);
    }
    for dispatch in batch.dispatches {
      self.remember_dispatch(dispatch);
    }
    for fact in batch.issue_observations {
      self.observation_revision = self.observation_revision.saturating_add(1);
      self.issue_revisions.insert((fact.repo.clone(), fact.number), self.observation_revision);
      self.issue_observations.insert((fact.repo.clone(), fact.number), fact);
    }
    for order in batch.refetch {
      self.refetch.insert(order.delivery.clone(), order);
    }
    if let Some(done) = batch.refetch_done {
      self.refetch.remove(&done);
      self.fetch_deadlines.remove(&done);
      self.issued_fetches.remove(&done);
    }
    if let Some((delivery, received_at)) = batch.webhook {
      self.webhooks.insert(delivery, received_at);
    }
    for (delivery, received_at) in batch.extra_webhooks {
      self.webhooks.insert(delivery, received_at);
    }
    if let Some(hash) = batch.config_hash {
      self.applied_hash = hash.to_hex();
    }
  }

  fn remember_dispatch(&mut self, record: DispatchRecord) {
    let slot = (record.repo.clone(), record.task.clone());
    match self.dispatches.get_mut(&slot) {
      | Some(current) if current.epoch == record.epoch && current.worker == record.worker => {
        current.dispatch = record.dispatch.or_else(|| current.dispatch.take());
        current.worktree = record.worktree.or_else(|| current.worktree.take());
      },
      | Some(current) if current.epoch > record.epoch => {},
      | _ => {
        self.dispatches.insert(slot, record);
      },
    }
  }

  /// RR27-003：削除するプールの未配送の起動命令（`superseded` にする。中断と通知は届ける）。
  fn removed_launches(&self, step: &PreparedStep) -> Vec<OutboxRecord> {
    let removed: Vec<&RepoId> = step.removed().iter().map(|(_, repo)| repo).collect();
    self
      .outbox
      .rows()
      .iter()
      .filter(|row| row.is_launch() && !self.needs_receipt(row) && removed.contains(&&row.repo))
      .cloned()
      .collect()
  }
}

/// 拒否した遷移の監査行。
pub(super) fn rejection_audit(repo: Option<&RepoId>, task: Option<&TaskUlid>, error: &GatewayError) -> AuditRecord {
  AuditRecord {
    event_type: "TransitionRejected",
    repo: repo.cloned(),
    task: task.cloned(),
    epoch: None,
    summary: json!({ "error": error.to_string() }),
  }
}

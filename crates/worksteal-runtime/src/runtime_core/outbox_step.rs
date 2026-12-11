//! Outbox の配送：配送前のフェンシング検査、`InFlight` の永続化、結果の記録、再起動時の復旧。

use worksteal_domain::TimestampSecs;

use super::outbox_rendering::notice;
use super::{CommitSink, DeliveryInput, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::outbox::dead_letter_key;
use crate::{
  CommitBatch, DeliveryOutcome, DispatchRecord, LieutenantNotice, OutboxPayload, OutboxRecord, OutboxStatus,
  OutboxTransition, RetrySchedule,
};

impl<S: CommitSink> RuntimeCore<S> {
  /// 期限の来た行を配送へ出す。起動命令は有効リースの世代と照合し、違えば `Superseded` にする。
  /// `InFlight` を書いてから要求を出すので、要求の後に落ちても再起動で再配送される（最低 1 回）。
  pub(super) fn dispatch_due(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    if !S::EMITS_REQUESTS {
      return;
    }
    let mut batch = CommitBatch::default();
    let mut requests = Vec::new();
    for key in self.outbox.due_keys(now) {
      let Some(row) = self.outbox.get(&key).cloned() else { continue };
      if row.is_launch() && !self.lease_matches(&row) {
        batch.transitions.push(transition(&row, OutboxStatus::Superseded, row.attempts, None));
        continue;
      }
      let attempt = row.attempts.saturating_add(1);
      batch.transitions.push(transition(&row, OutboxStatus::InFlight { attempt }, attempt, None));
      if let OutboxPayload::Launch(order) = &row.payload {
        batch.dispatches.push(DispatchRecord {
          repo: row.repo.clone(),
          worker: order.launch.worker.clone(),
          epoch: order.launch.epoch,
          task: order.launch.task.clone(),
          dispatch: None,
          worktree: None,
          started_at: now,
        });
      }
      requests.push(PortRequest::Deliver { key: row.key.clone(), payload: row.payload });
    }
    if self.record_side(batch, now, out) {
      out.requests.extend(requests);
    }
  }

  /// 配送の結果を記録する。`InFlight` でない行への結果（重複・古い結果）は捨てる。
  pub(super) fn on_delivery(&mut self, input: DeliveryInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let Some(row) = self.outbox.get(&input.key).cloned() else { return };
    let OutboxStatus::InFlight { attempt } = row.status else { return };
    let mut batch = CommitBatch::default();
    match input.outcome {
      | DeliveryOutcome::Launched { dispatch, worktree } => {
        batch.transitions.push(transition(&row, OutboxStatus::Delivered, attempt, None));
        if let OutboxPayload::Launch(order) = &row.payload {
          batch.dispatches.push(DispatchRecord {
            repo: row.repo.clone(),
            worker: order.launch.worker.clone(),
            epoch: order.launch.epoch,
            task: order.launch.task.clone(),
            dispatch: Some(dispatch),
            worktree: Some(worktree),
            started_at: now,
          });
        }
      },
      | DeliveryOutcome::Completed => {
        batch.transitions.push(transition(&row, OutboxStatus::Delivered, attempt, None));
      },
      | DeliveryOutcome::Failed(error) => {
        let status = RetrySchedule::after_failure(attempt, &error, now);
        batch.transitions.push(transition(&row, status, attempt, Some(format!("{:?}", error.kind()))));
        if status == OutboxStatus::DeadLetter {
          self.counters.outbox_dead_letters = self.counters.outbox_dead_letters.saturating_add(1);
          batch.outbox.extend(self.dead_letter_notice(&row, error.detail()));
        }
      },
    }
    self.record_side(batch, now, out);
  }

  /// 再起動の直後：配送中だった行を `FailedRetry(next_at = now)` に戻す（直後の配送で出し直す）。
  pub(super) fn recover_in_flight(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let transitions = self
      .outbox
      .rows()
      .iter()
      .filter_map(|row| match row.status {
        | OutboxStatus::InFlight { attempt } => {
          Some(transition(row, OutboxStatus::FailedRetry { attempt, next_at: now }, attempt, None))
        },
        | _ => None,
      })
      .collect();
    self.record_side(CommitBatch { transitions, ..CommitBatch::default() }, now, out);
  }

  /// `Notice` 以外の行をあきらめたときだけ、担当中将へ 1 通知らせる（`Notice` の死は連鎖させない）。
  fn dead_letter_notice(&self, row: &OutboxRecord, detail: &str) -> Option<OutboxRecord> {
    if row.is_notice() {
      return None;
    }
    let settings = self.settings(&row.repo).or_else(|| self.config.current().repositories().first())?;
    let key = dead_letter_key(&row.key).ok()?;
    let body = LieutenantNotice::DeliveryAbandoned {
      abandoned_key: row.key.clone(),
      task: row.task.clone(),
      detail: detail.to_string(),
    };
    let message = notice(&key, &row.repo, settings, body);
    Some(OutboxRecord::pending(key, row.repo.clone(), OutboxPayload::Notice(message)))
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
      .is_some_and(|lease| lease.epoch == epoch)
  }
}

fn transition(row: &OutboxRecord, status: OutboxStatus, attempts: u32, last_error: Option<String>) -> OutboxTransition {
  OutboxTransition { key: row.key.clone(), status, attempts, last_error }
}

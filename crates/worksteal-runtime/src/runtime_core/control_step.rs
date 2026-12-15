//! 制御ソケットからのタスク・プールの操作。

use worksteal_domain::{
  AuthorityDecision, DomainError, ExternalEscalationCause, TaskState, TimestampSecs, check_action_authority,
};

use super::assignment::Assignment;
use super::{CommitSink, ControlInput, ControlReply, PoolControl, RuntimeCore, RuntimeOutputs, TaskControl};
use crate::{GatewayCommand, GatewayError, PoolCommand, RepoId, TaskCommand, TaskUlid, WorkerCommand};

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn on_control(&mut self, input: ControlInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | ControlInput::Task(control) => self.on_task_control(control, now, out),
      | ControlInput::Pool(control) => self.on_pool_control(control, now, out),
      | ControlInput::Report(control) => self.on_report(control, now, out),
      | ControlInput::RenderMetrics => self.render_metrics(out),
    }
  }

  fn on_task_control(&mut self, control: TaskControl, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let (repo, command) = match control {
      | TaskControl::Enqueue { repo, linked_issues, parent_issue, blocked_by_issues, priority } => {
        let Ok(key) = self.fresh_task_key(now) else {
          out.replies.push(ControlReply::Rejected(GatewayError::Rejected(DomainError::OutOfRange)));
          return;
        };
        let command = TaskCommand::Enqueue { key, linked_issues, parent_issue, blocked_by_issues, priority };
        if self.accept(GatewayCommand::task(repo, command), now, out) {
          out.replies.push(ControlReply::Enqueued(TaskUlid::from_key(key)));
        }
        return;
      },
      | TaskControl::Exclude { repo, task } => (repo, TaskCommand::Exclude { task: task.to_key(), by_label: false }),
      | TaskControl::Unexclude { repo, task } => {
        (repo, TaskCommand::Unexclude { task: task.to_key(), by_label: false })
      },
      | TaskControl::Reprioritize { repo, task, priority } => {
        (repo, TaskCommand::Reprioritize { task: task.to_key(), priority })
      },
      | TaskControl::CompleteTask { repo, task } => match self.completion_command(&repo, &task) {
        | Ok(command) => (repo, command),
        | Err(error) => {
          out.replies.push(ControlReply::Rejected(error));
          return;
        },
      },
      | TaskControl::RecoverEscalated { repo, task } => {
        self.recover_escalated_task(repo, task, now, out);
        return;
      },
      | TaskControl::RequestRestricted { repo, task, action } => match check_action_authority(action) {
        | AuthorityDecision::Permitted => {
          out.replies.push(ControlReply::Accepted);
          return;
        },
        | AuthorityDecision::Escalate(restricted) => {
          let cause = ExternalEscalationCause::RestrictedAction(restricted);
          (repo, TaskCommand::Escalate { task: task.to_key(), cause })
        },
      },
      | TaskControl::PushLocal { repo, worker, task } => {
        (repo, TaskCommand::EnqueueLocal { worker, task: task.to_key() })
      },
    };
    self.accept_with_reply(GatewayCommand::task(repo, command), now, out);
  }

  /// Q16：閉じ漏れの後の完了は `complete_awaiting_task_manually`、`Escalated` の完了は `complete_escalated_task`。
  fn recover_escalated_task(&mut self, repo: RepoId, task: TaskUlid, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let mut batch = crate::CommitBatch::default();
    let mut reopened = None;
    if let Some(prior) = self.dispatches.get(&(repo.clone(), task.clone()))
      && let Ok(key) = crate::outbox::interrupt_key(&repo, &task, prior.epoch)
    {
      match self.sink.dead_letter_interrupt(&key) {
        | Ok(Some(mut row)) => {
          let transition = crate::OutboxTransition {
            key,
            status: crate::OutboxStatus::Pending,
            attempts: 0,
            last_error: Some("InterruptRecovered".into()),
            located_dispatch: None,
          };
          row.status = crate::OutboxStatus::Pending;
          row.attempts = 0;
          row.last_error = Some("InterruptRecovered".into());
          batch.transitions.push(transition);
          reopened = Some(row);
        },
        | Ok(None) => {},
        | Err(error) => {
          out.fatal = Some(super::FatalError::Store(error));
          return;
        },
      }
    }
    let command = GatewayCommand::task(repo, TaskCommand::RecoverEscalated { task: task.to_key() });
    match self.gateway.prepare(command, now) {
      | Ok(step) => {
        let Some(rows) = self.render_effects(&step, super::outbox_rendering::RenderHints::default(), out) else {
          return;
        };
        batch.outbox.splice(0..0, rows);
        if self.commit_step(step, batch, out).is_some() {
          if let Some(row) = reopened {
            self.outbox.insert(row);
            self.dispatch_due(now, out);
          }
          out.replies.push(ControlReply::Accepted);
        }
      },
      | Err(error) => self.reject_command(crate::CommitBatch::default(), error, now, out),
    }
  }

  fn completion_command(&self, repo: &RepoId, task: &TaskUlid) -> Result<TaskCommand, GatewayError> {
    let key = task.to_key();
    let state = self
      .pool(repo)
      .ok_or_else(|| GatewayError::UnknownRepo(repo.clone()))?
      .tasks
      .iter()
      .find(|t| t.key == key)
      .map(|t| t.state)
      .ok_or(GatewayError::Rejected(DomainError::TaskNotFound))?;
    match state {
      | TaskState::AwaitingIssueClose => Ok(TaskCommand::CompleteAwaitingManually { task: key }),
      | TaskState::Escalated => Ok(TaskCommand::CompleteEscalated { task: key }),
      | _ => Err(GatewayError::Rejected(DomainError::InvalidStateTransition)),
    }
  }

  fn on_pool_control(&mut self, control: PoolControl, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let command = match control {
      | PoolControl::Pause { repo } => GatewayCommand::Pool(PoolCommand::Pause { repo }),
      | PoolControl::Resume { repo } => GatewayCommand::Pool(PoolCommand::Resume { repo }),
      | PoolControl::SetGlobalPause { paused } => GatewayCommand::Pool(PoolCommand::SetGlobalPaused { paused }),
      | PoolControl::RecoverWorker { repo, worker } => {
        GatewayCommand::Worker { repo, command: WorkerCommand::RecoverFaulted { worker } }
      },
      | PoolControl::ScheduleWorker { repo, worker } => {
        let reply = if self.is_gated(&repo) {
          ControlReply::Rejected(GatewayError::Rejected(DomainError::InvalidStateTransition))
        } else {
          match self.assign_one(&repo, &worker, now, out) {
            | Assignment::Assigned
            | Assignment::Parked
            | Assignment::Nothing
            | Assignment::Escalated
            | Assignment::Planned => ControlReply::Accepted,
            | Assignment::Failed(error) => ControlReply::Rejected(error),
            | Assignment::Aborted => return,
          }
        };
        out.replies.push(reply);
        return;
      },
      | PoolControl::PlanSchedule { repo, worker } => {
        let reply = match self.gateway.plan_schedule(&repo, &worker, now) {
          | Ok(effects) => ControlReply::Planned(effects),
          | Err(error) => ControlReply::Rejected(error),
        };
        out.replies.push(reply);
        return;
      },
    };
    self.accept_with_reply(command, now, out);
  }

  /// 確定したら `true`（拒否の応答は `apply_command` が積む）。
  pub(super) fn accept(&mut self, command: GatewayCommand, now: TimestampSecs, out: &mut RuntimeOutputs) -> bool {
    self.apply_command(command, now, out).is_some()
  }

  pub(super) fn accept_with_reply(&mut self, command: GatewayCommand, now: TimestampSecs, out: &mut RuntimeOutputs) {
    if self.accept(command, now, out) {
      out.replies.push(ControlReply::Accepted);
    }
  }
}

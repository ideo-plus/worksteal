//! 1 本割当：前の担当があるタスクは作業ツリー検査の結果が来るまで確定せず（D3）、確定と同じトランザクションで
//! 旧担当への中断と担当中将への引き継ぎ通知を積む（Q13）。

use serde_json::json;
use worksteal_domain::{
  DomainEffect, ExternalEscalationCause, FencingEpoch, OrcaWorkerStatus, TaskKey, TimestampSecs,
  WorktreeHandoverDecision, decide_worktree_handover,
};

use super::commit_flow::rejection_audit;
use super::outbox_rendering::notice;
use super::pending_assignments::InspectionSlot;
use super::{CommitSink, FatalError, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::outbox::{handover_key, interrupt_key};
use crate::{
  AuditRecord, ChildWorktreePlan, CommitBatch, DispatchRecord, GatewayCommand, InterruptOrder, LieutenantNotice,
  OrcaStatusSample, OutboxPayload, OutboxRecord, PortError, PreparedStep, RepoId, TaskCommand, TaskUlid, TickCommand,
  WorkerId, WorktreeAssignment, WorktreeBase, WorktreeInspection,
};

/// 1 本割当の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Assignment {
  /// 世代を発行して確定した。
  Assigned,
  /// 割り当てるタスクがなかった。
  Nothing,
  /// 作業ツリー検査の結果を待つ（確定していない）。
  Parked,
  /// 引き継げないのでタスクを `Escalated` にした（世代は進めない）。
  Escalated,
  /// 拒否か確定の失敗。
  Failed,
}

/// 割り当てられる起動命令（`SpawnWorker`・`ResumeWorker`）。
struct Granted {
  task: TaskKey,
  epoch: FencingEpoch,
  worker: WorkerId,
}

impl<S: CommitSink> RuntimeCore<S> {
  /// `ScheduleOne` を準備し、前の担当の有無で確定・検査待ち・エスカレーションを選ぶ。
  pub(super) fn assign_one(
    &mut self,
    repo: &RepoId,
    worker: &WorkerId,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let command =
      GatewayCommand::Tick { repo: repo.clone(), command: TickCommand::ScheduleOne { worker: worker.clone() } };
    let step = match self.gateway.prepare(command, now) {
      | Ok(step) => step,
      | Err(error) => {
        let batch = CommitBatch { audits: vec![rejection_audit(Some(repo), None, &error)], ..CommitBatch::default() };
        self.record_side(batch, now, out);
        return Assignment::Failed;
      },
    };
    let Some(granted) = granted(&step) else { return Assignment::Nothing };
    let task = TaskUlid::from_key(granted.task);
    let prior = self.dispatches.get(&(repo.clone(), task.clone())).filter(|prior| prior.epoch < granted.epoch).cloned();
    let Some(prior) = prior else {
      return self.commit_assignment(step, None, out);
    };
    match self.pending.take_inspection(repo, &task) {
      | Some(InspectionSlot::Done(result)) => self.decide_handover(step, &granted, prior, result, now, out),
      | Some(InspectionSlot::Requested) => {
        self.pending.set_inspection(repo, &task, InspectionSlot::Requested);
        Assignment::Parked
      },
      | None => self.request_inspection(repo, &task, &prior, now, out),
    }
  }

  fn request_inspection(
    &mut self,
    repo: &RepoId,
    task: &TaskUlid,
    prior: &DispatchRecord,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let Some(worktree) = prior.worktree.clone() else {
      return self.escalate_unsafe(repo, task, "prior worktree is unknown", now, out);
    };
    if S::EMITS_REQUESTS {
      out.requests.push(PortRequest::InspectWorktree { repo: repo.clone(), task: task.clone(), worktree });
      self.pending.set_inspection(repo, task, InspectionSlot::Requested);
    }
    Assignment::Parked
  }

  /// N13：`existing_worktree_handover_safe = inspection.unpushed_safe ∧ 旧ワーカーの exited` で判定する。
  fn decide_handover(
    &mut self,
    step: PreparedStep,
    granted: &Granted,
    prior: DispatchRecord,
    result: Result<WorktreeInspection, PortError>,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let repo = prior.repo.clone();
    let task = prior.task.clone();
    let Ok(inspection) = result else {
      return self.escalate_unsafe(&repo, &task, "worktree inspection failed", now, out);
    };
    let Some(policy) = self.settings(&repo).map(|settings| settings.worktree.unpushed_diff_policy) else {
      return Assignment::Failed;
    };
    let safe = inspection.unpushed_safe && self.prior_exited(&prior);
    let decision = decide_worktree_handover(inspection.state, policy, safe);
    let Some(assignment) = self.handover_worktree(decision, &prior, granted) else {
      return self.escalate_unsafe(&repo, &task, "unpushed diff cannot be handed over safely", now, out);
    };
    self.commit_assignment(step, Some((prior, assignment)), out)
  }

  /// 旧ワーカーの直近の Orca 状態が終了（`Completed`・`Errored`）なら真。`Unknown`・標本なしは偽（安全側）。
  fn prior_exited(&self, prior: &DispatchRecord) -> bool {
    matches!(
      self.samples.get(&(prior.repo.clone(), prior.worker.clone())),
      Some(OrcaStatusSample::Known(OrcaWorkerStatus::Completed | OrcaWorkerStatus::Errored))
    )
  }

  fn handover_worktree(
    &self,
    decision: WorktreeHandoverDecision,
    prior: &DispatchRecord,
    granted: &Granted,
  ) -> Option<WorktreeAssignment> {
    let plan =
      |base| ChildWorktreePlan { repo: prior.repo.clone(), base, task: prior.task.clone(), epoch: granted.epoch };
    match decision {
      | WorktreeHandoverDecision::NewChildWorktreeFromPr { pr_number } => {
        Some(WorktreeAssignment::NewChild(plan(WorktreeBase::Pr(pr_number))))
      },
      | WorktreeHandoverDecision::NewChildWorktreeFromPushedBranch => {
        let prefix = &self.settings(&prior.repo)?.worktree.child_worktree_prefix;
        let ulid = prior.task.as_str();
        let branch = format!("{prefix}-{}", ulid.get(ulid.len().saturating_sub(8)..).unwrap_or(ulid));
        Some(WorktreeAssignment::NewChild(plan(WorktreeBase::PushedBranch(branch))))
      },
      | WorktreeHandoverDecision::HandoverExistingWorktree => prior.worktree.clone().map(WorktreeAssignment::Existing),
      | WorktreeHandoverDecision::NewChildWorktreeFromBase => {
        Some(WorktreeAssignment::NewChild(plan(WorktreeBase::DefaultBranch)))
      },
      | WorktreeHandoverDecision::EscalatePreservingDiff => None,
    }
  }

  /// 割当を確定する。前の担当があれば、旧世代の中断と引き継ぎ通知を同じトランザクションで積む（Q13）。
  fn commit_assignment(
    &mut self,
    step: PreparedStep,
    handover: Option<(DispatchRecord, WorktreeAssignment)>,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let Some(new) = granted(&step) else { return Assignment::Failed };
    let worktree = handover.as_ref().map(|(_, assignment)| (new.task, assignment.clone()));
    let Some(mut rows) = self.render_effects(&step, worktree, out) else { return Assignment::Failed };
    if let Some((prior, _)) = &handover {
      match self.handover_rows(&step, prior) {
        | Ok(extra) => rows.extend(extra),
        | Err(detail) => {
          out.fatal = Some(FatalError::Inconsistent(detail));
          return Assignment::Failed;
        },
      }
    }
    let batch = CommitBatch { outbox: rows, ..CommitBatch::default() };
    if self.commit_step(step, batch, out).is_some() { Assignment::Assigned } else { Assignment::Failed }
  }

  fn handover_rows(&self, step: &PreparedStep, prior: &DispatchRecord) -> Result<Vec<OutboxRecord>, String> {
    let new = granted(step).ok_or("assignment has no launch effect")?;
    let settings = self.settings(&prior.repo).ok_or("repository is not configured")?;
    let interrupt = InterruptOrder {
      worker: prior.worker.clone(),
      dispatch: prior.dispatch.clone(),
      task: prior.task.clone(),
      stale_epoch: prior.epoch,
    };
    let interrupt_key = interrupt_key(&prior.repo, &prior.task, prior.epoch).map_err(|e| e.to_string())?;
    let handover_key = handover_key(&prior.repo, &prior.task, new.epoch).map_err(|e| e.to_string())?;
    let body = LieutenantNotice::Handover {
      task: prior.task.clone(),
      old_worker: prior.worker.clone(),
      stale_epoch: prior.epoch,
      new_worker: new.worker,
      new_epoch: new.epoch,
    };
    let message = notice(&handover_key, &prior.repo, settings, body);
    Ok(vec![
      OutboxRecord::pending(interrupt_key, prior.repo.clone(), OutboxPayload::Interrupt(interrupt)),
      OutboxRecord::pending(handover_key, prior.repo.clone(), OutboxPayload::Notice(message)),
    ])
  }

  /// 引き継げないタスクを `escalate_task(UnpushedDiffUnsafe)` で `Escalated` にする（世代は進めない）。
  fn escalate_unsafe(
    &mut self,
    repo: &RepoId,
    task: &TaskUlid,
    reason: &str,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let command = GatewayCommand::task(
      repo.clone(),
      TaskCommand::Escalate { task: task.to_key(), cause: ExternalEscalationCause::UnpushedDiffUnsafe },
    );
    let audit = AuditRecord {
      event_type: "WorktreeHandoverEscalated",
      repo: Some(repo.clone()),
      task: Some(task.clone()),
      epoch: None,
      summary: json!({ "reason": reason }),
    };
    let batch = CommitBatch { audits: vec![audit], ..CommitBatch::default() };
    match self.apply_command_with(command, batch, now, out) {
      | Some(_) => Assignment::Escalated,
      | None => Assignment::Failed,
    }
  }
}

/// ステップの起動命令（`SpawnWorker`・`ResumeWorker`）。
fn granted(step: &PreparedStep) -> Option<Granted> {
  step.effects().iter().find_map(|effect| match effect {
    | DomainEffect::SpawnWorker { worker_key, task_key, epoch }
    | DomainEffect::ResumeWorker { worker_key, task_key, epoch } => {
      Some(Granted { task: *task_key, epoch: *epoch, worker: step.interns().worker_id(*worker_key).cloned()? })
    },
    | _ => None,
  })
}

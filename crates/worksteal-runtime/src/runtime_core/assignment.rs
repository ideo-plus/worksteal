//! 1 本割当：前の担当があるタスクは作業ツリー検査の結果が来るまで確定せず（D3）、確定と同じトランザクションで
//! 旧担当への中断と担当 Orca Bot への引き継ぎ通知を積む（Q13）。

use serde_json::json;
use worksteal_domain::{
  DomainEffect, ExternalEscalationCause, FencingEpoch, OrcaWorkerStatus, PrNumber, TaskKey, TimestampSecs,
  WorktreeHandoverDecision, decide_worktree_handover,
};

use super::commit_flow::rejection_audit;
use super::outbox_rendering::{RenderHints, notice};
use super::pending_assignments::{InspectionSlot, RecheckedHandover};
use super::{CommitSink, FatalError, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::outbox::{handover_key, interrupt_key};
use crate::{
  AuditRecord, ChildWorktreePlan, CommitBatch, DispatchRecord, GatewayCommand, GatewayError, InterruptOrder,
  LieutenantNotice, OrcaStatusSample, OutboxPayload, OutboxRecord, PreparedStep, RepoId, TaskCommand, TaskUlid,
  TickCommand, WorkerId, WorktreeAssignment, WorktreeBase, WorktreeInspection, WorktreePath,
};

/// 1 本割当の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Assignment {
  /// 世代を発行して確定した。
  Assigned,
  /// 割り当てるタスクがなかった。
  Nothing,
  /// 作業ツリー検査の結果を待つ（確定していない）。
  Parked,
  /// 引き継げないのでタスクを `Escalated` にした（世代は進めない）。
  Escalated,
  /// 計画の核：割当かエスカレーションを計画として書いただけで、状態は変わらない。
  Planned,
  /// 準備を拒否した（監査行を書いた。状態は変わらない）。
  Failed(GatewayError),
  /// 確定できなかった（`fatal`、またはエスカレーションの拒否の応答を出力済み）。
  Aborted,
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
      | Err(error) => return self.reject(repo, None, error, now, out),
    };
    let Some(granted) = granted(&step) else { return Assignment::Nothing };
    let task = TaskUlid::from_key(granted.task);
    let prior = self.dispatches.get(&(repo.clone(), task.clone())).filter(|prior| prior.epoch < granted.epoch).cloned();
    let Some(prior) = prior else {
      return self.commit_assignment(step, None, out);
    };
    let fresh_since = self.inspection_fresh_since(now);
    match self.pending.take_inspection(repo, &task).filter(|slot| slot.at().get() >= fresh_since) {
      | Some(InspectionSlot::Done { prior: inspected, inspection, .. }) if inspected == prior => {
        if inspection.safe_existing_handover()
          && let Some(worktree) = prior.worktree.clone()
        {
          return self.park_inspection(&prior, Some(worker), worktree, now, out);
        }
        match self.plan_handover(&granted, &prior, &inspection, now, out) {
          | Ok(assignment) => self.commit_assignment(step, Some((prior, assignment)), out),
          | Err(outcome) => outcome,
        }
      },
      | Some(slot @ (InspectionSlot::Requested { .. } | InspectionSlot::Confirming { .. })) => {
        self.pending.set_inspection(repo, &task, slot);
        Assignment::Parked
      },
      | None | Some(InspectionSlot::Done { .. }) => {
        let requested = self.request_inspection(repo, &task, &prior, now, out);
        if S::EMITS_REQUESTS || requested != Assignment::Parked {
          return requested;
        }
        // 計画の核は検査を要求できないので、検査を待たずにスティールを計画として出す（取り込まない）。
        self.commit_assignment(step, None, out)
      },
    }
  }

  /// 検査不能なら、同じ旧担当のまま次の割当を待っているタスクを直ちに昇格する。
  pub(super) fn fail_inspection(&mut self, prior: &DispatchRecord, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let key = prior.task.to_key();
    if self.dispatches.get(&(prior.repo.clone(), prior.task.clone())) == Some(prior)
      && self.pool(&prior.repo).is_some_and(|pool| {
        pool.tasks.iter().any(|task| task.key == key && task.state == worksteal_domain::TaskState::Queued)
      })
    {
      self.escalate_unsafe(prior, "worktree inspection failed", now, out);
    }
  }

  /// 再検査を要求した担当と世代がまだ割当候補のときだけ、最新結果を消費する。
  pub(super) fn confirm_handover(
    &mut self,
    handover: RecheckedHandover,
    needs_gate: bool,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let prior = &handover.prior;
    let repo = &prior.repo;
    let task = &prior.task;
    if self.dispatches.get(&(repo.clone(), task.clone())) != Some(prior) {
      return;
    }
    let command = GatewayCommand::Tick {
      repo: repo.clone(),
      command: TickCommand::ScheduleOne { worker: handover.worker.clone() },
    };
    let Ok(step) = self.gateway.prepare(command, now) else { return };
    let Some(granted) = granted(&step).filter(|candidate| candidate.task == task.to_key()) else { return };
    let Ok(assignment) = self.plan_handover(&granted, prior, &handover.inspection, now, out) else { return };
    if needs_gate {
      let repo = repo.clone();
      self.gated_round(&repo, now, Some(handover), out);
    } else {
      self.commit_assignment(step, Some((handover.prior, assignment)), out);
    }
  }

  /// 拒否を監査行に残して `Failed` を返す（`ScheduleWorker` はこれを `Rejected` で応答する）。
  fn reject(
    &mut self,
    repo: &RepoId,
    task: Option<&TaskUlid>,
    error: GatewayError,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let batch = CommitBatch { audits: vec![rejection_audit(Some(repo), task, &error)], ..CommitBatch::default() };
    if self.record_side(batch, now, out) { Assignment::Failed(error) } else { Assignment::Aborted }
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
      return self.escalate_unsafe(prior, "prior worktree is unknown", now, out);
    };
    let audit = AuditRecord {
      event_type: "WorktreeInspectionRequested",
      repo: Some(repo.clone()),
      task: Some(task.clone()),
      epoch: Some(prior.epoch.get()),
      summary: json!({ "worktree": worktree.as_path().display().to_string(), "prior_worker": prior.worker.as_str() }),
    };
    if !self.record_side(CommitBatch { audits: vec![audit], ..CommitBatch::default() }, now, out) {
      return Assignment::Aborted;
    }
    self.park_inspection(prior, None, worktree, now, out)
  }

  fn park_inspection(
    &mut self,
    prior: &DispatchRecord,
    worker: Option<&WorkerId>,
    worktree: WorktreePath,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    if S::EMITS_REQUESTS {
      let Some(seq) = self.pending.inspection_seq() else {
        out.fatal = Some(FatalError::Inconsistent("inspection sequence exhausted".into()));
        return Assignment::Aborted;
      };
      let slot = match worker {
        | Some(worker) => InspectionSlot::Confirming { seq, at: now, worker: worker.clone(), prior: prior.clone() },
        | None => InspectionSlot::Requested { seq, at: now, prior: prior.clone() },
      };
      self.pending.set_inspection(&prior.repo, &prior.task, slot);
      Self::request(
        out,
        PortRequest::InspectWorktree { seq, repo: prior.repo.clone(), task: prior.task.clone(), worktree },
      );
    }
    Assignment::Parked
  }

  /// N13：`existing_worktree_handover_safe = inspection.unpushed_safe ∧ 旧ワーカーの exited` で判定する。
  fn plan_handover(
    &mut self,
    granted: &Granted,
    prior: &DispatchRecord,
    inspection: &WorktreeInspection,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Result<WorktreeAssignment, Assignment> {
    let repo = prior.repo.clone();
    let task = prior.task.clone();
    let Some(policy) = self.settings(&repo).map(|settings| settings.worktree.unpushed_diff_policy) else {
      return Err(self.reject(&repo, Some(&task), GatewayError::UnknownRepo(repo.clone()), now, out));
    };
    let safe = inspection.unpushed_safe && self.prior_exited(prior);
    let decision = decide_worktree_handover(inspection.state, policy, safe);
    let pr_base = |pr| self.pr_base(&repo, pr);
    let Some(assignment) = handover_worktree(decision, prior, granted, inspection.pushed_branch.clone(), pr_base)
    else {
      return Err(self.escalate_unsafe(prior, "unpushed diff cannot be handed over safely", now, out));
    };
    Ok(assignment)
  }

  /// 旧ワーカーの、旧担当の世代で採った直近の Orca 状態が終了（`Completed`・`Errored`）なら真。
  /// 別の世代の標本・`Unknown`・標本なしは偽（安全側）。
  fn prior_exited(&self, prior: &DispatchRecord) -> bool {
    matches!(
      self.samples.get(&(prior.repo.clone(), prior.worker.clone(), prior.epoch)),
      Some(OrcaStatusSample::Known(OrcaWorkerStatus::Completed | OrcaWorkerStatus::Errored))
    )
  }

  /// 割当を確定する。前の担当があれば、旧世代の中断と引き継ぎ通知を同じトランザクションで積む（Q13）。
  fn commit_assignment(
    &mut self,
    step: PreparedStep,
    handover: Option<(DispatchRecord, WorktreeAssignment)>,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let Some(new) = granted(&step) else { return Assignment::Aborted };
    let launch = handover.as_ref().map(|(_, assignment)| (new.task, assignment.clone()));
    let hints = RenderHints { launch, ..RenderHints::default() };
    let Some(mut rows) = self.render_effects(&step, hints, out) else { return Assignment::Aborted };
    if let Some((prior, _)) = &handover {
      match self.handover_rows(&step, prior) {
        | Ok(extra) => rows.extend(extra),
        | Err(detail) => {
          out.fatal = Some(FatalError::Inconsistent(detail));
          return Assignment::Aborted;
        },
      }
    }
    let batch = CommitBatch { outbox: rows, ..CommitBatch::default() };
    if !S::EMITS_REQUESTS {
      return if self.plan_step(step, &batch, out) { Assignment::Planned } else { Assignment::Aborted };
    }
    if self.commit_step(step, batch, out).is_some() { Assignment::Assigned } else { Assignment::Aborted }
  }

  fn handover_rows(&self, step: &PreparedStep, prior: &DispatchRecord) -> Result<Vec<OutboxRecord>, String> {
    let new = granted(step).ok_or("assignment has no launch effect")?;
    let settings = self.settings(&prior.repo).ok_or("repository is not configured")?;
    let interrupt = InterruptOrder {
      lookup_run: prior.lookup_run.clone(),
      repo: prior.repo.clone(),
      channel: Some(settings.escalation.channel),
      target_bot: Some(settings.escalation.target_bot.clone()),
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
  /// 通知には旧担当の作業ツリーを載せる（描画時の `dispatches` は新しい担当の行に置き換わりうるので、ここで渡す）。
  fn escalate_unsafe(
    &mut self,
    prior: &DispatchRecord,
    reason: &str,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Assignment {
    let (repo, task) = (&prior.repo, &prior.task);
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
    if !S::EMITS_REQUESTS {
      let planned = self.plan_command_with(command, batch, prior.worktree.clone(), now, out);
      return if planned { Assignment::Planned } else { Assignment::Aborted };
    }
    match self.apply_command_with(command, batch, prior.worktree.clone(), now, out) {
      | Some(_) => Assignment::Escalated,
      | None => Assignment::Aborted,
    }
  }
}

/// 引き継ぎの判定を作業ツリーの割当にする。push 済みブランチからの続行は、検査で見つけたブランチの実名を使い、
/// 名前が分からなければ引き継がない（`None`。呼び出し側がエスカレーションする）。
fn handover_worktree(
  decision: WorktreeHandoverDecision,
  prior: &DispatchRecord,
  granted: &Granted,
  pushed_branch: Option<String>,
  pr_base: impl Fn(PrNumber) -> WorktreeBase,
) -> Option<WorktreeAssignment> {
  let plan =
    |base| ChildWorktreePlan { repo: prior.repo.clone(), base, task: prior.task.clone(), epoch: granted.epoch };
  match decision {
    | WorktreeHandoverDecision::NewChildWorktreeFromPr { pr_number } => {
      Some(WorktreeAssignment::NewChild(plan(pr_base(pr_number))))
    },
    | WorktreeHandoverDecision::NewChildWorktreeFromPushedBranch => {
      pushed_branch.map(|branch| WorktreeAssignment::NewChild(plan(WorktreeBase::PushedBranch(branch))))
    },
    | WorktreeHandoverDecision::HandoverExistingWorktree => prior.worktree.clone().map(WorktreeAssignment::Existing),
    | WorktreeHandoverDecision::NewChildWorktreeFromBase => {
      Some(WorktreeAssignment::NewChild(plan(WorktreeBase::DefaultBranch)))
    },
    | WorktreeHandoverDecision::EscalatePreservingDiff => None,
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

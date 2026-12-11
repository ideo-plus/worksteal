//! 確定するステップの効果を、配送内容を持った Outbox 行にする。

use worksteal_domain::{DomainEffect, FencingEpoch, TaskKey, WorkerKey};

use super::{CommitSink, FatalError, RuntimeCore, RuntimeOutputs};
use crate::outbox::effect_key;
use crate::{
  ChildWorktreePlan, InterruptOrder, KeyInternTable, LaunchOrder, LieutenantMessage, LieutenantNotice, ModelName,
  OutboxPayload, OutboxRecord, PreparedStep, RepoId, RepositorySettings, TaskUlid, WorkerId, WorkerLaunch,
  WorktreeAssignment, WorktreeBase,
};

/// 起動命令の作業ツリーを呼び出し側が決めた場合の指定（D3 の判定結果）。
pub(super) type WorktreeOverride = Option<(TaskKey, WorktreeAssignment)>;

impl<S: CommitSink> RuntimeCore<S> {
  /// ステップの効果を確定順の Outbox 行にする。組めなければ `fatal`（設定と状態の食い違い）。
  pub(super) fn render_effects(
    &self,
    step: &PreparedStep,
    worktree: WorktreeOverride,
    out: &mut RuntimeOutputs,
  ) -> Option<Vec<OutboxRecord>> {
    match self.try_render(step, worktree) {
      | Ok(rows) => Some(rows),
      | Err(detail) => {
        out.fatal = Some(FatalError::Inconsistent(detail));
        None
      },
    }
  }

  fn try_render(&self, step: &PreparedStep, worktree: WorktreeOverride) -> Result<Vec<OutboxRecord>, String> {
    let Some(repo_key) = step.outcome_repo() else {
      return Ok(Vec::new());
    };
    if step.effects().is_empty() {
      return Ok(Vec::new());
    }
    let repo = step.interns().repo_id(repo_key).cloned().ok_or("effects from an unknown repository")?;
    let settings = self.settings(&repo).ok_or_else(|| format!("repository `{repo}` is not configured"))?;
    let commit_seq = step.base_seq().saturating_add(1);
    let mut rows = Vec::new();
    for (index, effect) in step.effects().iter().enumerate() {
      let key = effect_key(effect, &repo, commit_seq, index).map_err(|e| e.to_string())?;
      let payload = self.effect_payload(effect, step, &repo, settings, &key, &worktree)?;
      rows.push(OutboxRecord::pending(key, repo.clone(), payload));
    }
    Ok(rows)
  }

  fn effect_payload(
    &self,
    effect: &DomainEffect,
    step: &PreparedStep,
    repo: &RepoId,
    settings: &RepositorySettings,
    key: &crate::IdempotencyKey,
    worktree: &WorktreeOverride,
  ) -> Result<OutboxPayload, String> {
    let interns = step.interns();
    match effect {
      | DomainEffect::SpawnWorker { worker_key, task_key, epoch } => {
        let launch = Launch { worker: worker_id(interns, *worker_key)?, task: *task_key, epoch: *epoch, resume: false };
        self.launch_payload(launch, step, repo, settings, key, worktree)
      },
      | DomainEffect::ResumeWorker { worker_key, task_key, epoch } => {
        let launch = Launch { worker: worker_id(interns, *worker_key)?, task: *task_key, epoch: *epoch, resume: true };
        self.launch_payload(launch, step, repo, settings, key, worktree)
      },
      | DomainEffect::InterruptWorker { worker_key, task_key, stale_epoch } => {
        let task = TaskUlid::from_key(*task_key);
        let dispatch = self
          .dispatches
          .get(&(repo.clone(), task.clone()))
          .filter(|d| d.epoch == *stale_epoch)
          .and_then(|d| d.dispatch.clone());
        let worker = worker_id(interns, *worker_key)?;
        Ok(OutboxPayload::Interrupt(InterruptOrder { worker, dispatch, task, stale_epoch: *stale_epoch }))
      },
      | DomainEffect::NotifyLieutenant { task_key, pr_number, reason, unclosed_issues } => {
        let body = LieutenantNotice::Escalated {
          task: TaskUlid::from_key(*task_key),
          reason: *reason,
          pr: *pr_number,
          unclosed_issues: unclosed_issues.clone(),
        };
        Ok(OutboxPayload::Notice(notice(key, repo, settings, body)))
      },
    }
  }

  fn launch_payload(
    &self,
    launch: Launch,
    step: &PreparedStep,
    repo: &RepoId,
    settings: &RepositorySettings,
    key: &crate::IdempotencyKey,
    worktree: &WorktreeOverride,
  ) -> Result<OutboxPayload, String> {
    let task = TaskUlid::from_key(launch.task);
    let assignment = match worktree {
      | Some((task_key, assignment)) if *task_key == launch.task => assignment.clone(),
      | _ => default_worktree(step, repo, &task, launch.task, launch.epoch),
    };
    let model = settings.allowed_models.first().ok_or("allowed_models is empty")?;
    let launch = WorkerLaunch {
      repo: repo.clone(),
      orca_repo_id: settings.orca_repo_id.clone(),
      worker: launch.worker,
      task,
      epoch: launch.epoch,
      resume: launch.resume,
      model: ModelName::parse(model).map_err(|e| e.to_string())?,
      worktree: assignment,
      idempotency_key: key.clone(),
    };
    Ok(OutboxPayload::Launch(LaunchOrder { launch, record_start: self.is_gated(repo) }))
  }
}

struct Launch {
  worker: WorkerId,
  task: TaskKey,
  epoch: FencingEpoch,
  resume: bool,
}

/// 担当中将への連絡（宛先はリポジトリの `escalation.target_bot`）。
pub(super) fn notice(
  key: &crate::IdempotencyKey,
  repo: &RepoId,
  settings: &RepositorySettings,
  body: LieutenantNotice,
) -> LieutenantMessage {
  LieutenantMessage {
    idempotency_key: key.clone(),
    repo: repo.clone(),
    target_bot: settings.escalation.target_bot.clone(),
    body,
  }
}

/// 前の担当がいない割当の作業ツリー：PR があればその PR から、なければ既定ブランチから子作業ツリーを作る。
fn default_worktree(
  step: &PreparedStep,
  repo: &RepoId,
  task: &TaskUlid,
  task_key: TaskKey,
  epoch: FencingEpoch,
) -> WorktreeAssignment {
  let pr = step.pools().iter().flat_map(|pool| pool.tasks.iter()).find(|t| t.key == task_key).and_then(|t| t.pr_number);
  let base = pr.map_or(WorktreeBase::DefaultBranch, WorktreeBase::Pr);
  WorktreeAssignment::NewChild(ChildWorktreePlan { repo: repo.clone(), base, task: task.clone(), epoch })
}

fn worker_id(interns: &KeyInternTable, key: WorkerKey) -> Result<WorkerId, String> {
  interns.worker_id(key).cloned().ok_or_else(|| format!("worker key {} has no external id", key.get()))
}

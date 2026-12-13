//! 確定するステップの効果を、配送内容を持った Outbox 行にする。

use worksteal_domain::{DomainEffect, EscalationReason, FencingEpoch, PrNumber, TaskKey, WorkerKey};

use super::{CommitSink, FatalError, RuntimeCore, RuntimeOutputs};
use crate::outbox::effect_key;
use crate::{
  ChildWorktreePlan, InterruptOrder, KeyInternTable, LaunchOrder, LieutenantMessage, LieutenantNotice, ModelName,
  OutboxPayload, OutboxRecord, PreparedStep, RepoId, RepositorySettings, TaskUlid, WorkerId, WorkerLaunch,
  WorktreeAssignment, WorktreeBase, WorktreeDisclosure, WorktreePath,
};

/// 起動命令の作業ツリーを呼び出し側が決めた場合の指定（D3 の判定結果）。
pub(super) type WorktreeOverride = Option<(TaskKey, WorktreeAssignment)>;

/// 呼び出し側だけが知る描画の材料。
#[derive(Default)]
pub(super) struct RenderHints {
  /// 起動命令の作業ツリー。
  pub launch: WorktreeOverride,
  /// 引き継げない未 push 差分の元の作業ツリー（`UnpushedDiffUnsafe` の通知に載せる。不明なら `None`）。
  pub unsafe_tree: Option<WorktreePath>,
}

impl<S: CommitSink> RuntimeCore<S> {
  /// ステップの効果を確定順の Outbox 行にする。組めなければ `fatal`（設定と状態の食い違い）。
  pub(super) fn render_effects(
    &self,
    step: &PreparedStep,
    hints: RenderHints,
    out: &mut RuntimeOutputs,
  ) -> Option<Vec<OutboxRecord>> {
    match self.try_render(step, &hints) {
      | Ok(rows) => Some(rows),
      | Err(detail) => {
        out.fatal = Some(FatalError::Inconsistent(detail));
        None
      },
    }
  }

  fn try_render(&self, step: &PreparedStep, hints: &RenderHints) -> Result<Vec<OutboxRecord>, String> {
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
      let payload = self.effect_payload(effect, step, &repo, settings, &key, hints)?;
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
    hints: &RenderHints,
  ) -> Result<OutboxPayload, String> {
    let interns = step.interns();
    match effect {
      | DomainEffect::SpawnWorker { worker_key, task_key, epoch } => {
        let launch = Launch { worker: worker_id(interns, *worker_key)?, task: *task_key, epoch: *epoch, resume: false };
        self.launch_payload(launch, step, repo, settings, key, &hints.launch)
      },
      | DomainEffect::ResumeWorker { worker_key, task_key, epoch } => {
        let launch = Launch { worker: worker_id(interns, *worker_key)?, task: *task_key, epoch: *epoch, resume: true };
        self.launch_payload(launch, step, repo, settings, key, &hints.launch)
      },
      | DomainEffect::InterruptWorker { worker_key, task_key, stale_epoch } => {
        let task = TaskUlid::from_key(*task_key);
        let prior = self.dispatches.get(&(repo.clone(), task.clone())).filter(|d| d.epoch == *stale_epoch);
        let worker = worker_id(interns, *worker_key)?;
        Ok(OutboxPayload::Interrupt(InterruptOrder {
          channel: Some(settings.escalation.channel),
          target_bot: Some(settings.escalation.target_bot.clone()),
          lookup_run: prior.and_then(|d| d.lookup_run.clone()),
          repo: repo.clone(),
          worker,
          dispatch: prior.and_then(|d| d.dispatch.clone()),
          task,
          stale_epoch: *stale_epoch,
        }))
      },
      | DomainEffect::NotifyLieutenant { task_key, pr_number, reason, unclosed_issues } => {
        let worktree = hints
          .unsafe_tree
          .clone()
          .filter(|_| *reason == EscalationReason::UnpushedDiffUnsafe)
          .map(|path| WorktreeDisclosure { path, channel: settings.escalation.channel });
        let body = LieutenantNotice::Escalated {
          task: TaskUlid::from_key(*task_key),
          reason: *reason,
          pr: *pr_number,
          unclosed_issues: unclosed_issues.clone(),
          worktree,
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
      | _ => self.default_worktree(step, repo, &task, launch.task, launch.epoch),
    };
    let owned = step.pools().iter().flat_map(|pool| pool.tasks.iter()).find(|t| t.key == launch.task);
    let model = settings.allowed_models.first().ok_or("allowed_models is empty")?;
    let launch = WorkerLaunch {
      repo: repo.clone(),
      orca_repo_id: settings.orca_repo_id.clone(),
      worker: launch.worker,
      task,
      epoch: launch.epoch,
      issues: owned.map(|t| t.linked_issues.clone()).unwrap_or_default(),
      pr: owned.and_then(|t| t.pr_number),
      resume: launch.resume,
      model: ModelName::parse(model).map_err(|e| e.to_string())?,
      worktree: assignment,
      idempotency_key: key.clone(),
    };
    Ok(OutboxPayload::Launch(LaunchOrder {
      agent: settings.allowed_agents.first().cloned(),
      launch,
      record_start: self.is_gated(repo),
    }))
  }
}

impl<S: CommitSink> RuntimeCore<S> {
  /// 前の担当がいない割当の作業ツリー：PR があればその PR の head から、なければ既定ブランチから子作業ツリーを作る。
  fn default_worktree(
    &self,
    step: &PreparedStep,
    repo: &RepoId,
    task: &TaskUlid,
    task_key: TaskKey,
    epoch: FencingEpoch,
  ) -> WorktreeAssignment {
    let pr =
      step.pools().iter().flat_map(|pool| pool.tasks.iter()).find(|t| t.key == task_key).and_then(|t| t.pr_number);
    let base = pr.map_or(WorktreeBase::DefaultBranch, |pr| self.pr_base(repo, pr));
    WorktreeAssignment::NewChild(ChildWorktreePlan { repo: repo.clone(), base, task: task.clone(), epoch })
  }

  /// REV31-004（案 b）：`git fetch` をしないので、PR の子作業ツリーは GitHub で観測した head ブランチ
  /// （`origin` の push 済みブランチ）から作る。head が分からない（未観測・フォーク）ときは `Pr` のまま残し、
  /// Git アダプタが取得済みでない `refs/pull/<n>/head` を拒否して配送を失敗させる（既定ブランチへは倒さない）。
  pub(super) fn pr_base(&self, repo: &RepoId, pr: PrNumber) -> WorktreeBase {
    self.pr_heads.get(&(repo.clone(), pr)).map_or(WorktreeBase::Pr(pr), |head| WorktreeBase::PushedBranch(head.clone()))
  }
}

struct Launch {
  worker: WorkerId,
  task: TaskKey,
  epoch: FencingEpoch,
  resume: bool,
}

/// 担当 Orca Bot への連絡（宛先はリポジトリの `escalation.target_bot`）。
pub(super) fn notice(
  key: &crate::IdempotencyKey,
  repo: &RepoId,
  settings: &RepositorySettings,
  body: LieutenantNotice,
) -> LieutenantMessage {
  LieutenantMessage {
    channel: None,
    idempotency_key: key.clone(),
    repo: repo.clone(),
    target_bot: settings.escalation.target_bot.clone(),
    body,
  }
}

fn worker_id(interns: &KeyInternTable, key: WorkerKey) -> Result<WorkerId, String> {
  interns.worker_id(key).cloned().ok_or_else(|| format!("worker key {} has no external id", key.get()))
}

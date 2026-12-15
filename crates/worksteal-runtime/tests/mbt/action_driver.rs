//! 31 action を `RuntimeInput` の列へ写す（D1〜D9 の扱いは各関数の説明のとおり）。
//!
//! 時刻は Quint の `now` をそのまま核へ渡す（`advanceTime` は入力を送らず、次の入力の時刻が進むだけ）。
//! 割当・盗みは `assignment_driver.rs`、GitHub の同期と観測は `github_driver.rs` に分ける。

use worksteal_domain::{FencingEpoch, OrcaWorkerStatus, PriorityTier, RequestedAction, TaskState};
use worksteal_runtime::{
  ConfigInput, ControlInput, ControlReply, HeartbeatInput, OrcaStatusSample, PoolControl, RepoId, ReportControl,
  RuntimeInput, TaskControl, TaskUlid, TimerInput, WorkerId, WorktreeActivity,
};

use crate::action_call::ActionCall;
use crate::applied::Applied;
use crate::github_driver::Delivery;
use crate::harness_mirror::HarnessMirror;
use crate::harness_world::{BASE_SECS, HarnessWorld, RepoKnobs, host_sample, rust_time};
use crate::key_map::{KeyMap, REPO_NAMES};
use crate::quint_state::QuintState;
use crate::undecidable::Undecidable;

/// Quint の無活動の失効の閾値（`inactivity_timeout_sec + grace_period_sec`）。
const INACTIVITY_LIMIT: i128 = 900 + 120;
/// Quint の `stale_pr_threshold_sec`。
pub const STALE_PR_THRESHOLD: i128 = 3600;

/// 1 ステップ分の写し。
pub struct ActionDriver<'a> {
  /// 世界。
  pub world: &'a mut HarnessWorld,
  /// ハーネス側の写し。
  pub mirror: &'a mut HarnessMirror,
  /// Quint の前状態。
  pub pre: &'a QuintState,
  /// Quint の次状態（`.fail()` なら `None`）。
  pub post: Option<&'a QuintState>,
  /// このステップで Rust へ送った入力の数。
  pub inputs: usize,
}

impl ActionDriver<'_> {
  /// 1 action を写す。
  pub fn apply(&mut self, call: &ActionCall) -> Result<Applied, String> {
    if worker_of(call).is_some_and(|w| self.mirror.detached.contains(&w)) {
      return Ok(Applied::Skipped(Undecidable::ReloadDroppedMappedSlot));
    }
    self.refresh_github()?;
    self.settle_held()?;
    match call {
      | ActionCall::EnqueueTask { .. } => self.enqueue(call),
      | ActionCall::SyncGitHubCloseIssue(_) | ActionCall::SyncGitHubAddBlocker(..) => self.sync_github(call),
      | ActionCall::SetTaskExcluded(key, by_label, flag) => self.set_excluded(*key, *by_label, *flag),
      | ActionCall::ObserveGitHub { key, kind, seq, obs_time, wh_id, is_poll } => {
        self.observe(*key, *kind, Delivery { seq: *seq, obs_time: *obs_time, wh_id: *wh_id, is_poll: *is_poll })
      },
      | ActionCall::CheckIssueCloseGrace(key) => self.check_close_grace(*key),
      | ActionCall::AssignTask(worker, key) => self.assign(*worker, *key),
      | ActionCall::StealTask(new, key, old) => self.steal(*new, *key, *old),
      | ActionCall::DryRunEvaluate(worker, key) | ActionCall::DryRunEvaluateSteal(worker, key, _) => {
        self.dry_run_evaluate(*worker, *key)
      },
      | ActionCall::PushToLocalDeque(worker, key) => self.push_local(*worker, *key),
      | ActionCall::PromoteStalePr(key) => self.promote_stale(*key),
      | ActionCall::CooldownExpire(key) => self.cooldown_expire(*key),
      | ActionCall::AttachPr(worker, key, pr, epoch) => self.attach_pr(*worker, *key, *pr, *epoch),
      | ActionCall::ReportComplete(worker, key, epoch) => self.report_complete(*worker, *key, *epoch),
      | ActionCall::ReloadRepoConfig(repo, max, policy, valid) => {
        self.reload(*repo, RepoKnobs { max_workers: *max, policy: *policy }, *valid)
      },
      | _ => self.apply_simple(call),
    }
  }

  /// 引数をそのまま 1 入力に写す action。
  fn apply_simple(&mut self, call: &ActionCall) -> Result<Applied, String> {
    let input = match call {
      | ActionCall::ReprioritizeTask(key, priority) => {
        self.task_control(*key, |repo, task| TaskControl::Reprioritize { repo, task, priority: *priority })?
      },
      | ActionCall::VerifyPushGate(key, epoch) => return self.verify_push_gate(*key, *epoch),
      | ActionCall::RequestRestrictedAction(key, action) => self.task_control(*key, |repo, task| {
        TaskControl::RequestRestricted { repo, task, action: RequestedAction::Restricted(*action) }
      })?,
      | ActionCall::ManualResolveEscalated(key, to_completed) => self.task_control(*key, |repo, task| {
        if *to_completed {
          TaskControl::CompleteTask { repo, task }
        } else {
          TaskControl::RecoverEscalated { repo, task }
        }
      })?,
      | ActionCall::SetGlobalPause(paused) => pool_input(PoolControl::SetGlobalPause { paused: *paused }),
      | ActionCall::SetRepoPause(repo, paused) => {
        let repo = KeyMap::repo(*repo)?;
        pool_input(if *paused { PoolControl::Pause { repo } } else { PoolControl::Resume { repo } })
      },
      | ActionCall::RecoverWorker(worker) => {
        let (repo, worker) = self.rust_worker(*worker)?;
        pool_input(PoolControl::RecoverWorker { repo, worker })
      },
      | ActionCall::UpdateHostResources(kern, lean, apalache) => {
        RuntimeInput::Heartbeat(HeartbeatInput::HostSampled(Ok(host_sample(*kern, *lean, *apalache)?)))
      },
      | ActionCall::HeartbeatExtend(worker, has_wt, has_hq) => {
        self.sample(*worker, OrcaWorkerStatus::Working, *has_wt, *has_hq)?
      },
      | ActionCall::HeartbeatFastFail(worker, status) => self.sample(*worker, *status, false, false)?,
      | ActionCall::HeartbeatObserveIdle(worker) => {
        if self.inactive_beyond_limit(*worker)? {
          return Ok(Applied::Skipped(Undecidable::IdleAfterInactivity));
        }
        self.sample(*worker, OrcaWorkerStatus::Idle, false, false)?
      },
      | ActionCall::HeartbeatExpireLease(worker) => {
        let status = if self.idle_observed(*worker)? { OrcaWorkerStatus::Idle } else { OrcaWorkerStatus::Working };
        self.sample(*worker, status, false, false)?
      },
      | ActionCall::SetDryRun(flag) | ActionCall::SetObserveMode(flag) => {
        self.mirror.dry_run = *flag;
        return Ok(Applied::Sent(Vec::new()));
      },
      | ActionCall::BeginPlanRound => return Ok(Applied::Sent(Vec::new())),
      | ActionCall::UpdateWorktreeState(key, worktree, safe4) => {
        self.mirror.worktrees.insert(*key, (*worktree, *safe4));
        return Ok(Applied::Sent(Vec::new()));
      },
      | ActionCall::DaemonRestart => {
        let host = self.post.unwrap_or(self.pre).host;
        self.world.boot(self.pre.now, host)?;
        self.inputs += 1;
        return Ok(Applied::Sent(Vec::new()));
      },
      | ActionCall::AdvanceTime(_) => return Ok(Applied::Sent(Vec::new())),
      | other => return Err(format!("{} is not a simple action", other.name())),
    };
    self.send(input).map(Applied::Sent)
  }

  /// `verifyPushGate`。Quint の前状態でリースが `Assigned` かつ世代が一致すれば `EpochValid`、そうでなければ拒否の
  /// 応答を求める（状態と計数の比較だけでは、計数を増やさない拒否と有効の応答を区別できない）。
  fn verify_push_gate(&mut self, key: u64, epoch: u64) -> Result<Applied, String> {
    let task = self.pre.task(key)?;
    let valid = task.state == TaskState::Assigned && task.active_lease.is_some_and(|lease| lease.epoch == epoch);
    let (repo, ulid) = self.rust_task(key)?;
    let replies =
      self.send(RuntimeInput::Control(ControlInput::Report(ReportControl::VerifyEpoch { repo, task: ulid, epoch })))?;
    Ok(match push_gate_problem(valid, &replies) {
      | Some(detail) => Applied::Mismatch(format!("verifyPushGate({key}, {epoch}): {detail}")),
      | None => Applied::Sent(replies),
    })
  }

  /// 入力を 1 つ流し、応答を返す。
  pub fn send(&mut self, input: RuntimeInput) -> Result<Vec<ControlReply>, String> {
    self.inputs += 1;
    self.world.drive(input, self.pre.now).map(|report| report.replies)
  }

  /// Quint のタスクの Rust 上のリポジトリと ULID。
  pub fn rust_task(&self, key: u64) -> Result<(RepoId, TaskUlid), String> {
    let task = self.pre.task(key)?;
    let ulid = self.world.keys.task(key).ok_or_else(|| format!("Quint task {key} has no Rust task"))?;
    Ok((KeyMap::repo(task.repo)?, ulid.clone()))
  }

  /// Quint のワーカーの Rust 上のリポジトリと ID。
  pub fn rust_worker(&self, worker: u64) -> Result<(RepoId, WorkerId), String> {
    let repo = self.pre.worker(worker)?.repo;
    Ok((KeyMap::repo(repo)?, self.world.keys.worker(worker)?.clone()))
  }

  fn task_control(
    &self,
    key: u64,
    build: impl FnOnce(RepoId, TaskUlid) -> TaskControl,
  ) -> Result<RuntimeInput, String> {
    let (repo, task) = self.rust_task(key)?;
    Ok(RuntimeInput::Control(ControlInput::Task(build(repo, task))))
  }

  fn sample(&self, worker: u64, status: OrcaWorkerStatus, has_wt: bool, has_hq: bool) -> Result<RuntimeInput, String> {
    let (repo, worker) = self.rust_worker(worker)?;
    let epoch = self.sampled_epoch(&repo, &worker)?;
    Ok(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo,
      worker,
      epoch,
      status: OrcaStatusSample::Known(status),
      activity: WorktreeActivity { has_worktree_process: has_wt, has_heavy_queue_job: has_hq },
    }))
  }

  /// 標本を採った dispatch の世代（RR37-003）。ワーカーが今持つリースの世代、なければそのワーカーの直近の
  /// dispatch の世代。どちらもなければ、どのリースとも一致しない最小の世代（核は旧世代の標本として数える）。
  fn sampled_epoch(&self, repo: &RepoId, worker: &WorkerId) -> Result<FencingEpoch, String> {
    let core = self.world.core()?;
    let view = core.view();
    let worker_key = view.interns().worker_key(worker);
    let leased = view
      .scheduler()
      .pools
      .iter()
      .filter(|pool| view.interns().repo_id(pool.repo_key) == Some(repo))
      .flat_map(|pool| pool.tasks.iter())
      .filter_map(|task| task.active_lease)
      .find(|lease| Some(lease.worker_key) == worker_key)
      .map(|lease| lease.epoch);
    let dispatched = || view.dispatches().filter(|d| &d.repo == repo && &d.worker == worker).map(|d| d.epoch).max();
    match leased.or_else(dispatched) {
      | Some(epoch) => Ok(epoch),
      | None => FencingEpoch::new(1).map_err(|e| format!("{e:?}")),
    }
  }

  fn current_lease(&self, worker: u64) -> Result<Option<crate::quint_task::QuintLease>, String> {
    let Some(key) = self.pre.worker(worker)?.current_task else { return Ok(None) };
    Ok(self.pre.task(key)?.active_lease)
  }

  fn inactive_beyond_limit(&self, worker: u64) -> Result<bool, String> {
    let now = i128::from(self.pre.now);
    Ok(self.current_lease(worker)?.is_some_and(|lease| now - lease.effective_activity_at > INACTIVITY_LIMIT))
  }

  fn idle_observed(&self, worker: u64) -> Result<bool, String> {
    Ok(self.current_lease(worker)?.is_some_and(|lease| lease.idle_observed_at.is_some()))
  }

  /// `enqueueTask`。キーは核が発行するので、Quint のキー重複は入力にならない。優先度と依存は Quint と同じく
  /// GitHub の状態から組む（制御ソケットの投入は優先度と依存を明示で受け取る）。
  fn enqueue(&mut self, call: &ActionCall) -> Result<Applied, String> {
    let ActionCall::EnqueueTask { key, repo, issues, parent, fallback, worktree, safe4 } = call else {
      return Err("not an enqueue".to_string());
    };
    if self.pre.tasks.contains_key(key) {
      return Ok(Applied::Skipped(Undecidable::DuplicateKeyIssuedByCore));
    }
    let conflicting = |same_repo: bool| {
      self.pre.tasks.values().any(|t| {
        t.state != TaskState::Completed
          && (!same_repo || t.repo == *repo)
          && t.linked_issues.iter().any(|i| issues.contains(i))
      })
    };
    if conflicting(false) && !conflicting(true) {
      return Ok(Applied::Skipped(Undecidable::CrossRepoIssueNamespace));
    }
    let github = &self.pre.github;
    let priority = if github.any_bug(issues) { PriorityTier::BugFirst } else { *fallback };
    let blocked: Vec<u64> = issues.iter().flat_map(|i| github.open_blockers_of(*i)).collect();
    let control = TaskControl::Enqueue {
      repo: KeyMap::repo(*repo)?,
      linked_issues: issues.iter().map(|i| KeyMap::issue(*i)).collect::<Result<_, _>>()?,
      parent_issue: parent.map(KeyMap::issue).transpose()?,
      blocked_by_issues: blocked.into_iter().map(KeyMap::issue).collect::<Result<_, _>>()?,
      priority,
    };
    let replies = self.send(RuntimeInput::Control(ControlInput::Task(control)))?;
    if let Some(ControlReply::Enqueued(task)) = replies.first() {
      self.world.keys.bind_task(*key, task.clone())?;
      self.mirror.worktrees.insert(*key, (*worktree, *safe4));
    }
    Ok(Applied::Sent(replies))
  }

  /// `setTaskExcluded`。ローカル除外は制御ソケット、ラベル除外は Issue のラベルの観測で写す。
  fn set_excluded(&mut self, key: u64, by_label: bool, flag: bool) -> Result<Applied, String> {
    if !by_label {
      let input = self.task_control(key, |repo, task| {
        if flag { TaskControl::Exclude { repo, task } } else { TaskControl::Unexclude { repo, task } }
      })?;
      return self.send(input).map(Applied::Sent);
    }
    let task = self.pre.task(key)?;
    if task.excluded_by_label == flag {
      return Ok(Applied::Sent(Vec::new()));
    }
    let observable = !task.linked_issues.is_empty()
      && self
        .world
        .task(key)
        .is_some_and(|(_, t)| !matches!(t.state, TaskState::Completed | TaskState::AwaitingIssueClose));
    if !observable {
      return Ok(Applied::Skipped(Undecidable::LabelWithoutObservableIssue));
    }
    for issue in &task.linked_issues {
      if flag {
        self.mirror.labelled.insert(*issue);
      } else {
        self.mirror.labelled.remove(issue);
      }
    }
    let replies = self.sync_repo(task.repo)?;
    Ok(Applied::Sent(replies))
  }

  /// `promoteStalePr`。Rust の昇格は全タスクを一括で見るタイマーなので、昇格が起きるのが `key` だけのときだけ送る。
  /// Rust は無活動時間を PR の最終更新（`pr_updated_at`）から数えるので、紐付けの後の観測で Rust の時計だけが進み
  /// 閾値に届いていなければ判定不能（Quint の `pr_opened_at` は紐付けでしか変わらない）。
  fn promote_stale(&mut self, key: u64) -> Result<Applied, String> {
    let now = i128::from(self.pre.now);
    let promoted: Vec<u64> = self
      .pre
      .tasks
      .values()
      .filter(|t| {
        t.state == TaskState::Queued
          && t.pr_number.is_some()
          && t.recovery_tier.is_none()
          && t.pr_opened_at.is_some_and(|at| now - at > STALE_PR_THRESHOLD)
      })
      .map(|t| t.key)
      .collect();
    if promoted.iter().any(|k| *k != key) {
      return Ok(Applied::Skipped(Undecidable::BatchGranularity));
    }
    if self.rust_pr_refreshed_within_threshold(key) {
      return Ok(Applied::Skipped(Undecidable::StalePrInactivityClock));
    }
    self.send(RuntimeInput::Timer(TimerInput::StalePrSweep)).map(Applied::Sent)
  }

  /// Rust の `pr_updated_at` が Quint の `pr_opened_at` より後で、Rust の無活動時間が閾値に届いていないか。
  fn rust_pr_refreshed_within_threshold(&self, key: u64) -> bool {
    let opened_at = self.pre.tasks.get(&key).and_then(|t| t.pr_opened_at);
    let updated_at = self.world.task(key).and_then(|(_, t)| t.pr_updated_at);
    match (opened_at, updated_at) {
      | (Some(opened_at), Some(updated_at)) => {
        let updated_at = i128::from(updated_at.get()) - i128::from(BASE_SECS);
        updated_at > opened_at && i128::from(self.pre.now) - updated_at <= STALE_PR_THRESHOLD
      },
      | _ => false,
    }
  }

  /// `cooldownExpire`。Rust の冷却の解除は期限の来た全タスクを動かすので、期限の来たのが `key` だけのときだけ送る。
  fn cooldown_expire(&mut self, key: u64) -> Result<Applied, String> {
    let now = i128::from(self.pre.now);
    let due = self.pre.tasks.values().filter(|t| t.state == TaskState::Cooldown && now >= t.cooldown_until);
    if due.map(|t| t.key).any(|k| k != key) {
      return Ok(Applied::Skipped(Undecidable::BatchGranularity));
    }
    self.send(RuntimeInput::Timer(TimerInput::CooldownSweep)).map(Applied::Sent)
  }

  /// Quint は報告者のワーカーも照合する。世代は一致するがワーカーが違う報告は、世代で担当を特定する Rust の
  /// 入力に写せない。
  fn reporter_differs(&self, worker: u64, key: u64, epoch: u64) -> Result<bool, String> {
    Ok(
      self
        .pre
        .task(key)?
        .active_lease
        .is_some_and(|lease| epoch != 0 && lease.epoch == epoch && lease.worker != worker),
    )
  }

  /// `attachPr`。D5：PR を紐付けた直後に、PR の `Open` の観測（更新時刻 `now`）を即時リコンシリエーションとして注入する。
  fn attach_pr(&mut self, worker: u64, key: u64, pr: u64, epoch: u64) -> Result<Applied, String> {
    if self.reporter_differs(worker, key, epoch)? {
      return Ok(Applied::Skipped(Undecidable::WorkerIdentityImpliedByEpoch));
    }
    let task = self.pre.task(key)?;
    let others = |same_repo: bool| {
      self.pre.tasks.values().any(|t| {
        t.key != key
          && t.state != TaskState::Completed
          && t.pr_number == Some(pr)
          && (!same_repo || t.repo == task.repo)
      })
    };
    let fenced = task.state == TaskState::Assigned && task.active_lease.is_some_and(|l| l.epoch == epoch);
    if fenced && others(false) && !others(true) {
      return Ok(Applied::Skipped(Undecidable::CrossRepoPrNamespace));
    }
    let (repo, ulid) = self.rust_task(key)?;
    let report = ReportControl::ReportStatus { repo, task: ulid, epoch, pr: Some(KeyMap::pr(pr)?) };
    let mut replies = self.send(RuntimeInput::Control(ControlInput::Report(report)))?;
    if replies.contains(&ControlReply::Accepted) {
      self.mirror.pr_states.insert(pr, worksteal_domain::ObservedGitHubState::Open);
      self.mirror.worktrees.entry(key).and_modify(|wt| wt.0 = crate::quint_worktree::QuintWorktree::PrExists);
      replies.extend(self.inject_pr_observation(key, pr, worksteal_domain::ObservedGitHubState::Open)?);
    }
    Ok(Applied::Sent(replies))
  }

  /// `reportComplete`。閉じた Issue は Quint の GitHub の状態から渡す。
  fn report_complete(&mut self, worker: u64, key: u64, epoch: u64) -> Result<Applied, String> {
    if self.reporter_differs(worker, key, epoch)? {
      return Ok(Applied::Skipped(Undecidable::WorkerIdentityImpliedByEpoch));
    }
    let closed = self.pre.task(key)?.linked_issues.iter().filter(|i| self.pre.github.closed_issues.contains(i));
    let closed_issues = closed.map(|i| KeyMap::issue(*i)).collect::<Result<_, _>>()?;
    let (repo, task) = self.rust_task(key)?;
    let report = ReportControl::ReportComplete { repo, task, epoch, closed_issues };
    self.send(RuntimeInput::Control(ControlInput::Report(report))).map(Applied::Sent)
  }

  /// `reloadRepoConfig`。リポジトリ `repo` の `max_workers` と方針を書き換えた（`valid = false` なら構文の壊れた）
  /// 設定ファイルで再読込させる。終わったら、ファイルを有効な設定（Quint が拒否したなら元の値）に戻す。
  fn reload(&mut self, repo: u64, knobs: RepoKnobs, valid: bool) -> Result<Applied, String> {
    let index = usize::try_from(repo).ok().and_then(|r| r.checked_sub(1)).filter(|i| *i < 2).ok_or("reload repo")?;
    let previous = self.world.knobs;
    self.world.knobs[index] = knobs;
    self.world.write_config(valid)?;
    let replies = self.send(RuntimeInput::Config(ConfigInput::ReloadRequested))?;
    let accepted = replies.iter().any(|r| matches!(r, ControlReply::Reloaded(..)));
    if !accepted {
      self.world.knobs = previous;
    }
    self.world.write_config(true)?;
    if !self.reconcile_slots()? {
      return Ok(Applied::Skipped(Undecidable::ReloadDroppedMappedSlot));
    }
    Ok(Applied::Sent(replies))
  }

  /// 再読込の後のスロットと Quint のワーカーの対応を直す。縮小で捨てたスロットが Quint で空き（`Idle`・deque 空）の
  /// ワーカーなら対応を外して比べず、拡大で足したスロットには外したワーカーを同じリポジトリの順に結び直す。
  /// 捨てたワーカーが Quint で空きでなければ偽（比べられない）。
  fn reconcile_slots(&mut self) -> Result<bool, String> {
    let slot_ids = self.slot_ids()?;
    let mapped: Vec<(u64, WorkerId)> = self.world.keys.workers().map(|(q, id)| (q, id.clone())).collect();
    for (quint, id) in mapped {
      if slot_ids.iter().any(|(_, slot)| *slot == id) {
        continue;
      }
      let worker = self.pre.worker(quint)?;
      if worker.status != worksteal_domain::WorkerSlotState::Idle || !worker.local_deque.is_empty() {
        return Ok(false);
      }
      self.world.keys.unbind_worker(quint);
      self.mirror.detached.insert(quint);
    }
    for (repo, id) in slot_ids {
      if self.world.keys.quint_worker(&id).is_some() {
        continue;
      }
      let candidate =
        self.mirror.detached.iter().copied().find(|q| self.pre.workers.get(q).is_some_and(|w| w.repo == repo));
      if let Some(quint) = candidate {
        self.mirror.detached.remove(&quint);
        self.world.keys.bind_worker(quint, id);
      }
    }
    Ok(true)
  }

  /// Rust の全スロットの（Quint のリポジトリ番号, ワーカー ID）。
  fn slot_ids(&self) -> Result<Vec<(u64, WorkerId)>, String> {
    let mut out = Vec::new();
    for (index, name) in REPO_NAMES.iter().enumerate() {
      let repo = RepoId::parse(name).map_err(|e| e.to_string())?;
      let quint_repo = u64::try_from(index + 1).map_err(|e| e.to_string())?;
      let Some(pool) = self.world.pool(&repo) else { continue };
      let interns = self.world.core()?.view().interns();
      for slot in &pool.slots {
        out.push((quint_repo, interns.worker_id(slot.worker_key).cloned().ok_or("slot worker id")?));
      }
    }
    Ok(out)
  }

  /// D4：MQ 脱落で Rust が `Cooldown` にしたタスクの待ち時間が明け、期限の来た `Cooldown` が保留中のものだけなら、
  /// その時点の `now` で冷却の解除を送って Quint の `Queued` にそろえる（時刻は巻き戻さず、未来の時刻も送らない）。
  fn settle_held(&mut self) -> Result<(), String> {
    let now = rust_time(self.pre.now);
    let mut due = Vec::new();
    let mut still_held = std::collections::BTreeSet::new();
    for key in &self.mirror.held {
      if let Some((_, task)) = self.world.task(*key)
        && task.state == TaskState::Cooldown
      {
        still_held.insert(*key);
        if task.retry.next_retry_at.is_some_and(|at| at <= now) {
          due.push(*key);
        }
      }
    }
    self.mirror.held = still_held;
    if due.is_empty() || self.other_cooldown_due(&due) {
      return Ok(());
    }
    self.send(RuntimeInput::Timer(TimerInput::CooldownSweep))?;
    for key in due {
      self.mirror.held.remove(&key);
    }
    Ok(())
  }

  fn other_cooldown_due(&self, held_due: &[u64]) -> bool {
    let now = rust_time(self.pre.now);
    self.pre.tasks.keys().filter(|k| !held_due.contains(k)).any(|k| {
      self
        .world
        .task(*k)
        .is_some_and(|(_, t)| t.state == TaskState::Cooldown && t.retry.next_retry_at.is_some_and(|at| at <= now))
    })
  }
}

/// Rust の入力でワーカーを指定する action のワーカー（報告は世代で担当を特定するので含めない）。
const fn worker_of(call: &ActionCall) -> Option<u64> {
  match call {
    | ActionCall::AssignTask(worker, _)
    | ActionCall::DryRunEvaluate(worker, _)
    | ActionCall::DryRunEvaluateSteal(worker, ..)
    | ActionCall::StealTask(worker, ..)
    | ActionCall::PushToLocalDeque(worker, _)
    | ActionCall::HeartbeatExtend(worker, ..)
    | ActionCall::HeartbeatObserveIdle(worker)
    | ActionCall::HeartbeatFastFail(worker, _)
    | ActionCall::HeartbeatExpireLease(worker)
    | ActionCall::RecoverWorker(worker) => Some(*worker),
    | _ => None,
  }
}

/// `verifyPushGate` の応答の食い違い（`valid` は Quint の前状態で世代が有効か）。
pub fn push_gate_problem(valid: bool, replies: &[ControlReply]) -> Option<String> {
  let epoch_valid = replies.contains(&ControlReply::EpochValid);
  let rejected = replies.iter().any(|r| matches!(r, ControlReply::Rejected(_)));
  match (valid, epoch_valid, rejected) {
    | (true, true, false) | (false, false, true) => None,
    | _ => Some(format!("expected {} but got {replies:?}", if valid { "EpochValid" } else { "a rejection" })),
  }
}

fn pool_input(control: PoolControl) -> RuntimeInput {
  RuntimeInput::Control(ControlInput::Pool(control))
}

#[cfg(test)]
mod tests {
  use worksteal_domain::DomainError;
  use worksteal_runtime::{ControlReply, GatewayError};

  use super::push_gate_problem;

  /// REV38-019：計数を増やさない拒否は、有効な世代への応答として通さない（逆も同じ）。
  #[test]
  fn a_push_gate_reply_must_match_the_epoch_validity() {
    let stale = ControlReply::Rejected(GatewayError::Rejected(DomainError::StaleEpoch));
    let other = ControlReply::Rejected(GatewayError::Rejected(DomainError::TaskNotFound));
    assert_eq!(push_gate_problem(true, &[ControlReply::EpochValid]), None);
    assert_eq!(push_gate_problem(false, &[stale]), None);
    assert!(push_gate_problem(true, &[other]).is_some(), "the current epoch was rejected");
    assert!(push_gate_problem(true, &[]).is_some(), "no reply for the current epoch");
    assert!(push_gate_problem(false, &[ControlReply::EpochValid]).is_some(), "a stale epoch was accepted");
    assert!(push_gate_problem(false, &[]).is_some(), "no reply for a stale epoch");
  }
}

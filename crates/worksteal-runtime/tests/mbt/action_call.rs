//! Quint の 34 action（引数つき）。

use worksteal_domain::{OrcaWorkerStatus, PriorityTier, RestrictedAction, WorktreePolicy};

use crate::observation_kind::ObservationKind;
use crate::quint_worktree::QuintWorktree;

/// action の呼び出し。整数はすべて Quint の値（キー・ワーカー・Issue・PR・世代・時刻）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionCall {
  /// `enqueueTask`。
  EnqueueTask {
    /// キー。
    key: u64,
    /// リポジトリ。
    repo: u64,
    /// Issue。
    issues: Vec<u64>,
    /// 親 Issue。
    parent: Option<u64>,
    /// 既定の優先度。
    fallback: PriorityTier,
    /// 作業ツリーの状態。
    worktree: QuintWorktree,
    /// 安全 4 条件。
    safe4: bool,
  },
  /// `syncGitHubCloseIssue`。
  SyncGitHubCloseIssue(u64),
  /// `syncGitHubAddBlocker`。
  SyncGitHubAddBlocker(u64, u64),
  /// `setTaskExcluded(key, by_label, flag)`。
  SetTaskExcluded(u64, bool, bool),
  /// `reprioritizeTask`。
  ReprioritizeTask(u64, PriorityTier),
  /// `promoteStalePr`。
  PromoteStalePr(u64),
  /// `pushToLocalDeque(worker, key)`。
  PushToLocalDeque(u64, u64),
  /// `assignTask(worker, key)`。
  AssignTask(u64, u64),
  /// `dryRunEvaluate(worker, key)`。
  DryRunEvaluate(u64, u64),
  /// `dryRunEvaluateSteal(new, key, old)`（計画専用のスティールの評価）。
  DryRunEvaluateSteal(u64, u64, u64),
  /// `beginPlanRound`（計画の巡の区切り。状態は変えない）。
  BeginPlanRound,
  /// `stealTask(new, key, old)`。
  StealTask(u64, u64, u64),
  /// `attachPr(worker, key, pr, epoch)`。
  AttachPr(u64, u64, u64, u64),
  /// `updateWorktreeState(key, wt, safe4)`。
  UpdateWorktreeState(u64, QuintWorktree, bool),
  /// `heartbeatExtend(worker, has_wt_proc, has_hq)`。
  HeartbeatExtend(u64, bool, bool),
  /// `heartbeatObserveIdle`。
  HeartbeatObserveIdle(u64),
  /// `heartbeatFastFail(worker, signal)`（Orca 上の状態に写したもの）。
  HeartbeatFastFail(u64, OrcaWorkerStatus),
  /// `heartbeatExpireLease`。
  HeartbeatExpireLease(u64),
  /// `cooldownExpire`。
  CooldownExpire(u64),
  /// `reportComplete(worker, key, epoch)`。
  ReportComplete(u64, u64, u64),
  /// `verifyPushGate(key, epoch)`。
  VerifyPushGate(u64, u64),
  /// `observeGitHub`。`kind` が決まらない副コーパスのステップは `None`。
  ObserveGitHub {
    /// キー。
    key: u64,
    /// 観測の種類。
    kind: Option<ObservationKind>,
    /// `obs_seq`。
    seq: u64,
    /// `obs_time`（Quint の時刻）。
    obs_time: u64,
    /// `webhook_id`。
    wh_id: u64,
    /// GraphQL のポーリングか（偽なら Webhook）。
    is_poll: bool,
  },
  /// `checkIssueCloseGrace`。
  CheckIssueCloseGrace(u64),
  /// `requestRestrictedAction`。
  RequestRestrictedAction(u64, RestrictedAction),
  /// `manualResolveEscalated(key, to_completed)`。
  ManualResolveEscalated(u64, bool),
  /// `setGlobalPause`。
  SetGlobalPause(bool),
  /// `setRepoPause`。
  SetRepoPause(u64, bool),
  /// `setDryRun`。
  SetDryRun(bool),
  /// `setObserveMode`（観測モード。計画専用の `dry_run` も一緒に立てる）。
  SetObserveMode(bool),
  /// `reloadRepoConfig(repo, max_workers, policy, schema_valid)`。
  ReloadRepoConfig(u64, u64, WorktreePolicy, bool),
  /// `updateHostResources(kern, lean, apalache)`。
  UpdateHostResources(u64, u64, u64),
  /// `recoverWorker`。
  RecoverWorker(u64),
  /// `daemonRestart`。
  DaemonRestart,
  /// `advanceTime`。
  AdvanceTime(u64),
}

impl ActionCall {
  /// 全 34 action の名前（Quint の表記）。
  pub const NAMES: [&'static str; 34] = [
    "enqueueTask",
    "syncGitHubCloseIssue",
    "syncGitHubAddBlocker",
    "setTaskExcluded",
    "reprioritizeTask",
    "promoteStalePr",
    "pushToLocalDeque",
    "assignTask",
    "dryRunEvaluate",
    "stealTask",
    "attachPr",
    "updateWorktreeState",
    "heartbeatExtend",
    "heartbeatObserveIdle",
    "heartbeatFastFail",
    "heartbeatExpireLease",
    "cooldownExpire",
    "reportComplete",
    "verifyPushGate",
    "observeGitHub",
    "checkIssueCloseGrace",
    "requestRestrictedAction",
    "manualResolveEscalated",
    "setGlobalPause",
    "setRepoPause",
    "setDryRun",
    "reloadRepoConfig",
    "updateHostResources",
    "recoverWorker",
    "daemonRestart",
    "advanceTime",
    "dryRunEvaluateSteal",
    "beginPlanRound",
    "setObserveMode",
  ];

  /// Quint の action 名。
  pub const fn name(&self) -> &'static str {
    let index = match self {
      | Self::EnqueueTask { .. } => 0,
      | Self::SyncGitHubCloseIssue(..) => 1,
      | Self::SyncGitHubAddBlocker(..) => 2,
      | Self::SetTaskExcluded(..) => 3,
      | Self::ReprioritizeTask(..) => 4,
      | Self::PromoteStalePr(..) => 5,
      | Self::PushToLocalDeque(..) => 6,
      | Self::AssignTask(..) => 7,
      | Self::DryRunEvaluate(..) => 8,
      | Self::StealTask(..) => 9,
      | Self::AttachPr(..) => 10,
      | Self::UpdateWorktreeState(..) => 11,
      | Self::HeartbeatExtend(..) => 12,
      | Self::HeartbeatObserveIdle(..) => 13,
      | Self::HeartbeatFastFail(..) => 14,
      | Self::HeartbeatExpireLease(..) => 15,
      | Self::CooldownExpire(..) => 16,
      | Self::ReportComplete(..) => 17,
      | Self::VerifyPushGate(..) => 18,
      | Self::ObserveGitHub { .. } => 19,
      | Self::CheckIssueCloseGrace(..) => 20,
      | Self::RequestRestrictedAction(..) => 21,
      | Self::ManualResolveEscalated(..) => 22,
      | Self::SetGlobalPause(..) => 23,
      | Self::SetRepoPause(..) => 24,
      | Self::SetDryRun(..) => 25,
      | Self::ReloadRepoConfig(..) => 26,
      | Self::UpdateHostResources(..) => 27,
      | Self::RecoverWorker(..) => 28,
      | Self::DaemonRestart => 29,
      | Self::AdvanceTime(..) => 30,
      | Self::DryRunEvaluateSteal(..) => 31,
      | Self::BeginPlanRound => 32,
      | Self::SetObserveMode(..) => 33,
    };
    Self::NAMES[index]
  }
}

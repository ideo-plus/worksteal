//! Imperative shell runtime for `worksteal`.
//!
//! Coordinates configuration loading, persistence, external ports, and the single event loop
//! while delegating all pure scheduling decisions to `worksteal-domain`.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

mod adapters;
mod config;
mod core_gateway;
mod fakes;
mod http;
mod ids;
mod ports;
mod process;
mod runtime_bootstrap;
mod secret;
mod storage;

pub use adapters::{
  ChildWorktreeLayout, ExitedOutput, GitHubGraphQlAdapter, GitWorktreeAdapter, HostBudgetMonitor, LabelPolicy,
  LieutenantNotifier, LocalWebhookServer, OrcaCaller, OrcaCliAdapter, PaginationLedger, Q_ISSUES, Q_MORE, Q_PRS,
  RateLimitWindow, RepoDisplayNames, StartGateClient, TASK_QUERY_MAX_ISSUES, classify_webhook, delivery_id_hash,
  map_ejection_reason, parse_github_timestamp, task_query, verify_github_signature,
};
pub use config::{
  ActiveConfig, ConfigErrorCode, ConfigHash, ConfigReport, ConfigViolation, DaemonMode, DaemonSettings, EnvLookup,
  EnvVarName, EscalationChannel, EscalationSettings, FieldPath, GlobalLimitsSettings, HeavyQueueSettings, LogFormat,
  LogLevel, MaxWorkersChange, MetricsSettings, ModelGlob, OrcaSettings, PollingAuthSource, PollingSettings,
  PrioritySettings, ProcessEnv, ReloadPlan, RepositorySettings, StorageSettings, ValidatedConfig, WebhookSettings,
  WorktreeSettings,
};
pub use core_gateway::{
  CoreGateway, FencedReport, GatewayCommand, GatewayError, HydrateError, ObservationCommand, PoolCommand, PreparedStep,
  TaskCommand, TickCommand, WorkerCommand,
};
pub use fakes::{
  FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, GitCall, GitHubCall, HostCall,
  OrcaCall,
};
pub use http::{HeadParse, HttpLimits, HttpReject, HttpResponse, LoopbackHttpListener, RequestHead, parse_head};
pub use ids::{
  EntropySource, IdError, KeyInternTable, ModelName, MonotonicUlidGenerator, OsEntropy, RepoId, TaskUlid, UlidError,
  WorkerId,
};
pub use ports::{
  BoundaryValueError, ChildWorktreePlan, ClockPort, DispatchId, GateDenial, GitHubPort, GitWorktreePort,
  HostBudgetPort, HostBudgetSample, IssueSnapshot, LieutenantMessage, LieutenantNotice, LieutenantNotifierPort,
  OrcaPort, OrcaStatusSample, PortBundle, PortError, PortErrorKind, PullRequestSnapshot, RepoSnapshot,
  ReportedViolation, StartGateVerdict, TaskSnapshot, TaskSnapshotRequest, WebhookDelivery, WebhookEvent, WorkerLaunch,
  WorktreeActivity, WorktreeAssignment, WorktreeBase, WorktreeInspection, WorktreePath,
};
pub use process::{AbsoluteProgram, BoundedProcessRunner, EnvValue, ProcessOutcome, ProcessSpec, ProgramError};
pub use runtime_bootstrap::RuntimeBootstrap;
pub use secret::SecretValue;
pub(crate) use storage::StoreBinding;
pub use storage::{
  HydrationInput, IdempotencyKey, LeaseRecord, PersistedStep, PoolRecord, SlotRecord, SqliteStore, StoreError,
  TaskRecord,
};

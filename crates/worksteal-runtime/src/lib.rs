//! Imperative shell runtime for `worksteal`.
//!
//! Coordinates configuration loading, persistence, external ports, and the single event loop
//! while delegating all pure scheduling decisions to `worksteal-domain`.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

mod adapters;
mod config;
mod control;
mod core_gateway;
mod daemon;
mod fakes;
mod http;
mod ids;
mod logging;
mod metrics;
mod outbox;
mod ports;
mod process;
mod runtime_bootstrap;
mod runtime_core;
mod secret;
mod startup_outcome;
mod storage;
mod sync_driver;

pub use adapters::{
  ChildWorktreeLayout, ExitedOutput, GitHubGraphQlAdapter, GitWorktreeAdapter, HostBudgetMonitor, LabelPolicy,
  LieutenantNotifier, LocalWebhookServer, OrcaCaller, OrcaCliAdapter, OrcaStatusReader, PaginationLedger, Q_ISSUES,
  Q_MORE, Q_PRS, RateLimitWindow, RepoDisplayNames, StartGateClient, TASK_QUERY_MAX_ISSUES, classify_webhook,
  delivery_id_hash, map_ejection_reason, parse_github_timestamp, task_query, verify_github_signature,
};
pub use config::{
  ActiveConfig, ConfigErrorCode, ConfigHash, ConfigReport, ConfigViolation, DaemonEffects, DaemonMode, DaemonSettings,
  EnvLookup, EnvVarName, EscalationChannel, EscalationSettings, FieldPath, GlobalLimitsSettings, HeavyQueueSettings,
  LogFormat, LogLevel, MaxWorkersChange, MetricsSettings, ModelGlob, OrcaSettings, PollingAuthSource, PollingSettings,
  PrioritySettings, ProcessEnv, ReloadPlan, RepositorySettings, StorageSettings, ValidatedConfig, WebhookSettings,
  WorktreeSettings, read_config_bounded,
};
pub use control::{
  ControlClient, ControlClientError, ControlCommand, ControlErrorCode, ControlFrame, ControlRequest, ControlResponse,
  ControlSocketServer, SocketPath,
};
pub use core_gateway::{
  CoreGateway, FencedReport, GatewayCommand, GatewayError, HydrateError, ObservationCommand, PoolCommand, PreparedStep,
  TaskCommand, TickCommand, WorkerCommand,
};
pub use daemon::{
  ControlTicket, DaemonExit, DaemonPorts, DaemonProcess, DaemonRunner, DatabasePresence, InstanceLock, ListenerCloser,
  ListenerSet, LoopMessage, ObserveAdapters, OfflineEvents, OfflineStatus, ProductionPorts, SecretsNotRead,
  ShutdownPlan, ShutdownSignal, SignalThread, StartupSequence, SystemClock, status_text,
};
pub use fakes::{
  FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, GitCall, GitHubCall, HostCall,
  OrcaCall,
};
pub use http::{HeadParse, HttpLimits, HttpReject, HttpResponse, LoopbackHttpListener, RequestHead, parse_head};
pub use ids::{
  EntropySource, IdError, InternStaging, KeyInternTable, ModelName, MonotonicUlidGenerator, OsEntropy, RepoId,
  TaskUlid, UlidError, WorkerId,
};
pub use logging::{LogEvent, LogRecord, LogSink};
pub use metrics::{MetricFamily, MetricsHttpServer, MetricsSnapshot, PROMETHEUS_CONTENT_TYPE, render_prometheus};
pub use outbox::{
  DeliveryOutcome, InterruptOrder, LaunchOrder, OutboxLedger, OutboxPayload, OutboxRecord, OutboxStatus,
  OutboxTransition, RetrySchedule,
};
pub use ports::{
  ActivityProbe, BoundaryValueError, ChildWorktreePlan, ClockPort, ClosedPullRequest, DispatchId, GateDenial,
  GitHubPort, GitWorktreePort, HostBudgetPort, HostBudgetSample, IssueSnapshot, LieutenantMessage, LieutenantNotice,
  LieutenantNotifierPort, LookupCause, ObservationPorts, OrcaPort, OrcaStatusPort, OrcaStatusSample, PortBundle,
  PortError, PortErrorKind, PullRequestSnapshot, RepoSnapshot, ReportedViolation, StartGateVerdict, StartReceipt,
  TaskSnapshot, TaskSnapshotRequest, WebhookDelivery, WebhookEvent, WorkerLaunch, WorkerLookup, WorktreeActivity,
  WorktreeAssignment, WorktreeBase, WorktreeDisclosure, WorktreeInspection, WorktreePath,
};
pub use process::{AbsoluteProgram, BoundedProcessRunner, EnvValue, ProcessOutcome, ProcessSpec, ProgramError};
pub use runtime_bootstrap::RuntimeBootstrap;
pub use runtime_core::{
  CommitSink, ConfigInput, ControlInput, ControlReply, DeliveryInput, DryRunSink, EnvSnapshot, FatalError, GateInput,
  HeartbeatInput, InterruptState, ObservationInput, PlannedOperation, PoolControl, PortRequest, ReportControl,
  RuntimeCore, RuntimeCounters, RuntimeEnvelope, RuntimeInput, RuntimeOutputs, RuntimeView, TaskControl, TimerInput,
  build_dry_run,
};
pub use secret::SecretValue;
pub use startup_outcome::StartupOutcome;
pub(crate) use storage::StoreBinding;
pub use storage::{
  AcknowledgedLaunch, AuditEventRow, AuditRecord, CommitBatch, CommitReceipt, ConfirmNotStartedKind,
  ConfirmNotStartedOutcome, DispatchRecord, HydrationInput, IdempotencyKey, IssueObservation, LaunchReconciliation,
  LeaseRecord, OPERATOR_CONFIRMED_NOT_STARTED, OrcaRunBinding, PersistedStep, PoolRecord, PrCoverage, ReadOnlySnapshot,
  RefetchOrder, ShellRecords, SlotRecord, SqliteStore, StopReconciler, StopReconciliation, StoreError, StoredMeta,
  TaskRecord, WebhookKey,
};
pub use sync_driver::{DriveReport, PortFailure, SyncDriver, deliver};

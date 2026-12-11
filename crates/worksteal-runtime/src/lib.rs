//! Imperative shell runtime for `worksteal`.
//!
//! Coordinates configuration loading, persistence, external ports, and the single event loop
//! while delegating all pure scheduling decisions to `worksteal-domain`.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

mod config;
mod core_gateway;
mod ids;
mod runtime_bootstrap;
mod storage;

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
pub use ids::{
  EntropySource, IdError, KeyInternTable, ModelName, MonotonicUlidGenerator, OsEntropy, RepoId, TaskUlid, UlidError,
  WorkerId,
};
pub use runtime_bootstrap::RuntimeBootstrap;
pub(crate) use storage::StoreBinding;
pub use storage::{
  HydrationInput, LeaseRecord, PersistedStep, PoolRecord, SlotRecord, SqliteStore, StoreError, TaskRecord,
};

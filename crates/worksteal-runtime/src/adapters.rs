//! 6 ポートの実アダプタ。外部システムごとの子モジュールに分け、並行する実装が互いのファイルに触れないようにする。
//! Webhook の受信口と、GraphQL と Webhook が共有する写像はこの階層に置く。

mod delivery_id_hash;
mod ejection_reason_map;
mod exited_output;
mod git;
mod github;
mod host;
mod lieutenant_notifier;
mod local_webhook_server;
mod orca;
mod webhook_payload;
mod webhook_signature;

pub use delivery_id_hash::delivery_id_hash;
pub use ejection_reason_map::{map_ejection_reason, map_webhook_ejection_reason};
pub use exited_output::ExitedOutput;
pub use git::{ChildWorktreeLayout, GitWorktreeAdapter};
pub use github::{
  GitHubGraphQlAdapter, LabelPolicy, PaginationLedger, Q_ISSUES, Q_MORE, Q_PRS, RateLimitWindow, TASK_QUERY_MAX_ISSUES,
  parse_github_timestamp, task_query,
};
pub use host::HostBudgetMonitor;
pub use lieutenant_notifier::LieutenantNotifier;
pub use local_webhook_server::LocalWebhookServer;
pub use orca::{OrcaCaller, OrcaCliAdapter, OrcaStatusReader, RepoDisplayNames, StartGateClient};
pub use webhook_payload::classify_webhook;
pub use webhook_signature::verify_github_signature;

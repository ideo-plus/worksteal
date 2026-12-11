//! 6 ポートの実アダプタ。外部システムごとの子モジュールに分け、並行する実装が互いのファイルに触れないようにする。

mod exited_output;
mod git;
mod github;
mod host;
mod lieutenant_notifier;
mod orca;

pub use exited_output::ExitedOutput;
pub use git::{ChildWorktreeLayout, GitWorktreeAdapter};
pub use host::HostBudgetMonitor;
pub use lieutenant_notifier::LieutenantNotifier;
pub use orca::{OrcaCaller, OrcaCliAdapter, RepoDisplayNames, StartGateClient};

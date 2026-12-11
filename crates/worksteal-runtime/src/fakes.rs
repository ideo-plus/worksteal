//! 6 ポートの決定論フェイク（乱数・実時刻を使わず、台本と呼び出し記録を持つ）。
//!
//! 常にコンパイルし、結合テストと `--dry-run` の両方から使える。記録の二重化を防ぐため `Clone` を実装しない。

mod fake_clock;
mod fake_git_worktree;
mod fake_github;
mod fake_host_budget;
mod fake_notifier;
mod fake_orca;
mod git_call;
mod github_call;
mod host_call;
mod orca_call;

pub use fake_clock::FakeClock;
pub use fake_git_worktree::FakeGitWorktree;
pub use fake_github::FakeGitHub;
pub use fake_host_budget::FakeHostBudget;
pub use fake_notifier::FakeNotifier;
pub use fake_orca::FakeOrca;
pub use git_call::GitCall;
pub use github_call::GitHubCall;
pub use host_call::HostCall;
pub use orca_call::OrcaCall;

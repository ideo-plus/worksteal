//! ドライバが 1 回の実行で使うポートの借用の束。

use super::{GitHubPort, GitWorktreePort, HostBudgetPort, LieutenantNotifierPort, OrcaPort};

/// ポートの借用の束。所有しないので、テストはフェイクを持ったまま実行後に呼び出し記録を読める。
/// `ClockPort` は入れない（時刻はドライバが読み、核へは値で渡す）。
pub struct PortBundle<'a> {
  /// GitHub。
  pub github: &'a mut dyn GitHubPort,
  /// Orca。
  pub orca: &'a mut dyn OrcaPort,
  /// Git 作業ツリー。
  pub git: &'a mut dyn GitWorktreePort,
  /// ホスト資源。
  pub host: &'a mut dyn HostBudgetPort,
  /// 担当 Orca Bot への連絡。
  pub notifier: &'a mut dyn LieutenantNotifierPort,
}

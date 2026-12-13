//! `confirm-not-started` の対象となった Outbox 行の種別（Issue #73 案 1a）。

/// `confirm-not-started` の対象となった Outbox 行の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmNotStartedKind {
  /// 未確定の起動命令（`SpawnWorker` / `ResumeWorker`）。
  Launch,
  /// dispatch 不明の停止命令（`InterruptWorker`）。
  Interrupt,
}

impl ConfirmNotStartedKind {
  /// 構造化ログ・JSON 出力用の固定名。
  pub const fn as_str(self) -> &'static str {
    match self {
      | Self::Launch => "launch",
      | Self::Interrupt => "interrupt",
    }
  }
}

//! 構造化ログの出来事（`event` と固定の `msg` の組）。

use crate::LogLevel;

const EVENTS: [(LogEvent, &str, LogLevel, &str); 22] = [
  (LogEvent::DaemonStarting, "daemon_starting", LogLevel::Info, "daemon is starting"),
  (LogEvent::DaemonReady, "daemon_ready", LogLevel::Info, "daemon is accepting requests"),
  (LogEvent::StartupFailed, "startup_failed", LogLevel::Error, "daemon could not start"),
  (LogEvent::ShutdownRequested, "shutdown_requested", LogLevel::Info, "shutdown was requested"),
  (LogEvent::ShutdownComplete, "shutdown_complete", LogLevel::Info, "daemon stopped"),
  (LogEvent::ShutdownTimedOut, "shutdown_timed_out", LogLevel::Warn, "a listener did not stop in time"),
  (LogEvent::ReloadRequested, "reload_requested", LogLevel::Info, "configuration reload was requested"),
  (LogEvent::ReloadApplied, "reload_applied", LogLevel::Info, "configuration reload was applied"),
  (LogEvent::ReloadRejected, "reload_rejected", LogLevel::Warn, "configuration reload was rejected"),
  (LogEvent::ControlRejected, "control_rejected", LogLevel::Info, "a control request was rejected"),
  (LogEvent::PortFailed, "port_failed", LogLevel::Warn, "an external port call failed"),
  (LogEvent::HostSampleFailed, "host_sample_failed", LogLevel::Warn, "host resource sampling failed"),
  (
    LogEvent::PlannedOperation,
    "planned_operation",
    LogLevel::Info,
    "a step was planned; nothing was written and no port was called",
  ),
  (
    LogEvent::PlannedOperationQuiet,
    "planned_operation",
    LogLevel::Debug,
    "a step was planned; nothing was written and no port was called",
  ),
  (LogEvent::DatabaseAbsent, "database_absent", LogLevel::Info, "the database does not exist yet; starting empty"),
  (
    LogEvent::ObserveReloadRejected,
    "reload_rejected",
    LogLevel::Warn,
    "observe mode does not reload; restart the daemon to apply the configuration",
  ),
  (LogEvent::PollCompleted, "poll_completed", LogLevel::Info, "a repository snapshot was fetched from GitHub"),
  (LogEvent::MaintenanceDone, "maintenance_done", LogLevel::Debug, "retention maintenance finished"),
  (
    LogEvent::FatalStop,
    "fatal_stop",
    LogLevel::Error,
    "the runtime core failed to commit; restarting from the database",
  ),
  (
    LogEvent::MetricsNonLoopback,
    "metrics_non_loopback",
    LogLevel::Error,
    "metrics.bind_addr must be a loopback address",
  ),
  (LogEvent::ListenerFailed, "listener_failed", LogLevel::Error, "a listener stopped accepting connections"),
  (LogEvent::SignalReceived, "signal_received", LogLevel::Debug, "a signal was received"),
];

/// 出来事。文面は固定で、外部の文字列（標準出力・標準エラー・本文・応答・設定の生の値）を載せない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogEvent {
  /// 起動の開始。
  DaemonStarting,
  /// 受付の開始。
  DaemonReady,
  /// 起動の失敗（`code` に終了コードの理由）。
  StartupFailed,
  /// 停止の要求。
  ShutdownRequested,
  /// 停止の完了。
  ShutdownComplete,
  /// 受信口の停止が期限内に終わらなかった。
  ShutdownTimedOut,
  /// 再読込の要求。
  ReloadRequested,
  /// 再読込の適用。
  ReloadApplied,
  /// 再読込の拒否。
  ReloadRejected,
  /// 制御要求の拒否（`code` に符号）。
  ControlRejected,
  /// ポートの呼び出しの失敗（`port`・`code` に種類）。
  PortFailed,
  /// ホスト資源の観測の失敗。
  HostSampleFailed,
  /// 計画の核が確定するはずのステップを計画として出した（`repo`・`commit`・`plan`。観測の取り込みはメモリに反映済み、
  /// 割当の判定は反映しない。DB にもポートにも触れていない）。
  PlannedOperation,
  /// 監査行だけの計画、または直前と同じ判定の計画（debug）。
  PlannedOperationQuiet,
  /// 計画の核が、DB がまだ無いので空の初期状態から始めた（`path`）。
  DatabaseAbsent,
  /// 観測モードが再読込を拒否した。
  ObserveReloadRejected,
  /// GitHub のポーリングで 1 リポジトリの状態を取れた（`repo`・`issues`・`pull_requests`・`duration_ms`）。
  PollCompleted,
  /// 保持期限の刈り込みの完了。
  MaintenanceDone,
  /// 核の確定の失敗で止まる。
  FatalStop,
  /// `/metrics` の待ち受けがループバックでない。
  MetricsNonLoopback,
  /// 受信口が受け付けに失敗し続けた。
  ListenerFailed,
  /// シグナルを受けた。
  SignalReceived,
}

impl LogEvent {
  fn entry(self) -> Option<&'static (Self, &'static str, LogLevel, &'static str)> {
    EVENTS.iter().find(|(event, ..)| *event == self)
  }

  /// `event` 欄の名前。
  pub fn name(self) -> &'static str {
    self.entry().map_or("unknown", |(_, name, ..)| name)
  }

  /// 既定の重要度。
  pub fn level(self) -> LogLevel {
    self.entry().map_or(LogLevel::Info, |(_, _, level, _)| *level)
  }

  /// `msg` 欄の固定の文面。
  pub fn message(self) -> &'static str {
    self.entry().map_or("", |(.., message)| message)
  }
}

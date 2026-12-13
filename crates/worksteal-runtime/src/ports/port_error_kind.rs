//! ポート失敗の種類（Outbox の再試行判断に使う）。

use super::LookupCause;

/// ポート失敗の種類。再試行するかどうかは種類だけで決まる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortErrorKind {
  /// 子プロセスの起動失敗・タイムアウト。再試行する。
  Unavailable,
  /// 429・クォータ。再試行する（バックオフを長めに取る）。
  RateLimited,
  /// worker-start を送信したが、起動の有無を確定できない。照合だけを再試行する。
  StartUnconfirmed,
  /// 照合で不在や担当を確定できず保留した。自動再起動せず原因別に通知する。
  LookupHeld(LookupCause),
  /// `worker-stop` が `stop_unknown`（終了未証明）を返した。再停止せず `worker-show` で監視する。
  StopUnknown,
  /// 応答の形が想定外（JSON の欠損・未知の値）。再試行しない。
  Malformed,
  /// 相手が明示的に拒否した（存在しない dispatch・権限なし）。再試行しない。
  Rejected,
}

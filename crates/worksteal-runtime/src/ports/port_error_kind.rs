//! ポート失敗の種類（Outbox の再試行判断に使う）。

/// ポート失敗の種類。再試行するかどうかは種類だけで決まる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortErrorKind {
  /// 子プロセスの起動失敗・タイムアウト。再試行する。
  Unavailable,
  /// 429・クォータ。再試行する（バックオフを長めに取る）。
  RateLimited,
  /// worker-start を送信したが、起動の有無を確定できない。照合だけを再試行する。
  StartUnconfirmed,
  /// 応答の形が想定外（JSON の欠損・未知の値）。再試行しない。
  Malformed,
  /// 相手が明示的に拒否した（存在しない dispatch・権限なし）。再試行しない。
  Rejected,
}

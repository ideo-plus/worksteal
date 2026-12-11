//! Outbox 行の配送状態（6 状態）。

use worksteal_domain::TimestampSecs;

/// 配送状態。`attempt` はこれまでに `InFlight` にした回数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxStatus {
  /// 確定直後。まだ配送していない。
  Pending,
  /// 配送要求を出した（結果を待っている）。
  InFlight {
    /// 何回目の配送か（1 始まり）。
    attempt: u32,
  },
  /// 配送が完了した。
  Delivered,
  /// 再試行可能な失敗。`next_at` 以降に再配送する。
  FailedRetry {
    /// 失敗した配送の回数。
    attempt: u32,
    /// 次に配送してよい時刻。
    next_at: TimestampSecs,
  },
  /// 上限到達か再試行しない失敗で配送をあきらめた。
  DeadLetter,
  /// 配送前のフェンシング検査で無効になった起動命令、または削除されたプールの起動命令。
  Superseded,
}

impl OutboxStatus {
  /// 完了・あきらめ・無効化のいずれでもない（配送の対象になりうる）。
  pub const fn is_open(self) -> bool {
    matches!(self, Self::Pending | Self::InFlight { .. } | Self::FailedRetry { .. })
  }

  /// `now` の時点で配送要求を出してよい。
  pub fn is_due(self, now: TimestampSecs) -> bool {
    match self {
      | Self::Pending => true,
      | Self::FailedRetry { next_at, .. } => next_at <= now,
      | _ => false,
    }
  }

  /// `outbox_entries.status` の値。
  pub const fn column(self) -> &'static str {
    match self {
      | Self::Pending => "pending",
      | Self::InFlight { .. } => "in_flight",
      | Self::Delivered => "delivered",
      | Self::FailedRetry { .. } => "failed_retry",
      | Self::DeadLetter => "dead_letter",
      | Self::Superseded => "superseded",
    }
  }

  /// `status`・`attempt`・`next_at` の列から復元する。値域外は `None`。
  pub fn from_columns(status: &str, attempt: u32, next_at: Option<TimestampSecs>) -> Option<Self> {
    match (status, next_at) {
      | ("pending", _) => Some(Self::Pending),
      | ("in_flight", _) => Some(Self::InFlight { attempt }),
      | ("delivered", _) => Some(Self::Delivered),
      | ("failed_retry", Some(next_at)) => Some(Self::FailedRetry { attempt, next_at }),
      | ("dead_letter", _) => Some(Self::DeadLetter),
      | ("superseded", _) => Some(Self::Superseded),
      | _ => None,
    }
  }
}

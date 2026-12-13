//! 照合を保留した原因（B1・Issue #73）。

use super::PortErrorKind;

/// 照合を保留した原因。運用者への通知とログの符号に使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupCause {
  /// 一覧に印が見えない、または未読の頁がある。Orca の全件性の契約が未確認なので不在を確定しない。
  Unconfirmed,
  /// 同じ印の task・dispatch が複数ある、または印の task に dispatch がまだ見えない（重複のほか、登録の時間差でも起きうる）。
  Ambiguous,
  /// 一覧の形が想定外（題名の欠落・重複した ID・頁の続け方が不明・出力の上限超過）。
  Malformed,
  /// 一覧・頁・行の Run が照合した Run と違う、または Run の識別子が無い。
  OtherRun,
  /// Orca が照合の要求を拒否した。
  Refused,
  /// 一覧を取得できなかった（一時的な失敗）。
  Unavailable,
}

impl LookupCause {
  /// ログと通知の固定の名前。
  pub const fn name(self) -> &'static str {
    match self {
      | Self::Unconfirmed => "unconfirmed",
      | Self::Ambiguous => "ambiguous",
      | Self::Malformed => "malformed",
      | Self::OtherRun => "other_run",
      | Self::Refused => "refused",
      | Self::Unavailable => "unavailable",
    }
  }

  /// ログ・metrics の `kind` の固定の符号（他の失敗の種類と重ならない）。
  pub const fn code(self) -> &'static str {
    match self {
      | Self::Unconfirmed => "lookup_held_unconfirmed",
      | Self::Ambiguous => "lookup_held_ambiguous",
      | Self::Malformed => "lookup_held_malformed",
      | Self::OtherRun => "lookup_held_other_run",
      | Self::Refused => "lookup_held_refused",
      | Self::Unavailable => "lookup_held_unavailable",
    }
  }

  /// 原因を名前から戻す（保存した通知の復元）。
  pub fn parse(name: &str) -> Option<Self> {
    [Self::Unconfirmed, Self::Ambiguous, Self::Malformed, Self::OtherRun, Self::Refused, Self::Unavailable]
      .into_iter()
      .find(|cause| cause.name() == name)
  }

  /// 照合の失敗の種類から原因を決める。保留済みの失敗はその原因を保つ。
  pub const fn of(kind: PortErrorKind) -> Self {
    match kind {
      | PortErrorKind::LookupHeld(cause) => cause,
      | PortErrorKind::Rejected => Self::Refused,
      | PortErrorKind::Malformed => Self::Malformed,
      | PortErrorKind::Unavailable
      | PortErrorKind::RateLimited
      | PortErrorKind::StartUnconfirmed
      | PortErrorKind::StopUnknown => Self::Unavailable,
    }
  }
}

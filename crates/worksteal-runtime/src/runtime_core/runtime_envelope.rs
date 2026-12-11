//! 核へ渡す 1 入力（時刻つき）。

use worksteal_domain::TimestampSecs;

use super::RuntimeInput;

/// 時刻はドライバだけが読み、値として核へ渡す（核は時計を持たない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEnvelope {
  /// 単調な現在時刻（ドライバが後退を直前の値で抑える）。
  pub now: TimestampSecs,
  /// 入力。
  pub input: RuntimeInput,
}

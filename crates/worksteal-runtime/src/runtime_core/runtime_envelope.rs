//! 核へ渡す 1 入力（時刻つき）。

use worksteal_domain::TimestampSecs;

use super::RuntimeInput;

/// 時刻はドライバだけが読み、値として核へ渡す（核は時計を持たない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEnvelope {
  /// 現在時刻。核は受け取った最大の値で後退を抑える（同じ核ならドライバを作り直しても続く）。
  pub now: TimestampSecs,
  /// 入力。
  pub input: RuntimeInput,
}

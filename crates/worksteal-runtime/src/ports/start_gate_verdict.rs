//! 起動前ゲートの判定。

use super::GateDenial;

/// `claude-start-gate` の判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartGateVerdict {
  /// 起動してよい。
  Allowed,
  /// 起動してはならない。
  Denied(GateDenial),
}

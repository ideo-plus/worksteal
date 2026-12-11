//! 1 ステップの判定。

use crate::undecidable::Undecidable;

/// 一致・不一致・判定不能。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
  /// 射影が一致した。
  Match,
  /// 射影が食い違った（差分の説明）。
  Mismatch(String),
  /// 判定できなかった。
  Undecidable(Undecidable),
}

//! ハーネスが 1 action を Rust へ写した結果。

use worksteal_runtime::ControlReply;

use crate::undecidable::Undecidable;

/// 送った入力への応答、送らなかった（比べられない）理由、または比べる前に分かった食い違い。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
  /// 入力を送った（応答の列。何も送らない action は空）。
  Sent(Vec<ControlReply>),
  /// 判定不能。
  Skipped(Undecidable),
  /// 射影の比較の前に分かった食い違い（計画の中身など）。
  Mismatch(String),
}

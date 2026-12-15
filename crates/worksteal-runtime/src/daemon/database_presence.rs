//! 計画の核（dry-run・観測モード・`status --offline`）が読んだ状態 DB の有無。

/// 状態 DB の有無。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabasePresence {
  /// DB を読み取り専用で読んだ。
  Present,
  /// DB がまだ無いので、空の初期状態から始めた（DB は作っていない）。
  Absent,
}

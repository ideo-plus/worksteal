//! 永続化に成功したことの証明トークン（copy-apply-swap の「swap」に渡せる唯一の形）。

use crate::PreparedStep;

/// `SqliteStore::commit` が 1 トランザクションで書き終えた `PreparedStep`。作れるのは `storage` だけなので、
/// 永続化していないステップを `CoreGateway::commit` へ渡すことは型の上でできない。
#[derive(Debug)]
#[must_use = "a persisted step must be passed to `CoreGateway::commit`, or memory diverges from the database"]
pub struct PersistedStep(PreparedStep);

impl PersistedStep {
  pub(super) const fn new(step: PreparedStep) -> Self {
    Self(step)
  }

  /// 永続化済みのステップを取り出す（`CoreGateway::commit` だけが使う）。
  pub(crate) fn into_prepared(self) -> PreparedStep {
    self.0
  }
}

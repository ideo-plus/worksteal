//! 永続化に成功したことの証明トークン（copy-apply-swap の「swap」に渡せる唯一の形）。

use crate::PreparedStep;

/// `SqliteStore::commit` が 1 トランザクションで書き終えた `PreparedStep`。作れるのは `storage` と dry-run の
/// `DryRunSink`（`planned`）だけなので、本番の経路で永続化していないステップを `CoreGateway::commit` へ渡すことは
/// 型の上でできない。
#[derive(Debug)]
#[must_use = "a persisted step must be passed to `CoreGateway::commit`, or memory diverges from the database"]
pub struct PersistedStep(PreparedStep);

impl PersistedStep {
  pub(super) const fn new(step: PreparedStep) -> Self {
    Self(step)
  }

  /// `--dry-run` の計画として記録しただけのステップ。dry-run の核は書き込み可能な DB を持たないので、
  /// 計画した状態で次の判定を続けるためにだけメモリを進める（`DryRunSink` だけが使う）。
  pub(crate) const fn planned(step: PreparedStep) -> Self {
    Self(step)
  }

  /// 永続化済みのステップを取り出す（`CoreGateway::commit` だけが使う）。
  pub(crate) fn into_prepared(self) -> PreparedStep {
    self.0
  }
}

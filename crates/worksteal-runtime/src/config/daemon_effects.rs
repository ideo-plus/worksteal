//! デーモンの副作用の段階（`daemon.effects` と CLI の `--observe`・`--dry-run`）。

/// 副作用の段階。厳しい順に `DryRun`（外部を読みも書きもしない）＞ `Observe`（外部を読むだけ）＞ `Production`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum DaemonEffects {
  /// 本番：外部を読み書きし、状態 DB に確定する。
  #[default]
  Production,
  /// 観測モード：GitHub・ホスト資源・Orca ワーカーの状態を読み、計画を出す。書き込みは持たない。
  Observe,
  /// dry-run：外部に触れず、状態 DB の写しから計画を出す。
  DryRun,
}

impl DaemonEffects {
  /// YAML 上の綴りと値の対応表。
  pub(crate) const CHOICES: &[(&str, Self)] =
    &[("production", Self::Production), ("observe", Self::Observe), ("dry_run", Self::DryRun)];

  /// CLI と設定の合成：厳しい方を採る（設定が `dry_run` なら CLI の `--observe` でも外部を読まない）。
  #[must_use]
  pub fn stricter(self, other: Self) -> Self {
    self.max(other)
  }
}

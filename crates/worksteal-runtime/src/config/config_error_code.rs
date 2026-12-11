//! `worksteal.yaml` の検証・再読込で報告する `CFG_*` エラーコードの全列挙。

use core::fmt;

const NAMES: [&str; 26] = [
  "CFG_SYNTAX",
  "CFG_TOO_LARGE",
  "CFG_ALIAS_FORBIDDEN",
  "CFG_TAG_FORBIDDEN",
  "CFG_DEPTH_EXCEEDED",
  "CFG_DUPLICATE_KEY",
  "CFG_UNKNOWN_FIELD",
  "CFG_MISSING_FIELD",
  "CFG_TYPE_MISMATCH",
  "CFG_OUT_OF_RANGE",
  "CFG_INVALID_ENUM",
  "CFG_INVALID_FORMAT",
  "CFG_FORBIDDEN_VALUE",
  "CFG_EMPTY_COLLECTION",
  "CFG_INCONSISTENT",
  "CFG_PORT_CONFLICT",
  "CFG_DUPLICATE_REPO",
  "CFG_DUPLICATE_ORCA_REPO_ID",
  "CFG_DUPLICATE_CLONE_PATH",
  "CFG_INVALID_GLOB",
  "CFG_FORBIDDEN_MODEL",
  "CFG_ENV_VAR_UNSET",
  "CFG_RESTART_REQUIRED",
  "CFG_REPO_REMOVAL_BUSY",
  "CFG_SHRINK_BELOW_BUSY",
  "CFG_SOCKET_PATH_TOO_LONG",
];

/// 設定違反の種別（`docs/design/config-schema.md` §3.3 と 1 対 1 に対応する）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConfigErrorCode {
  /// YAML 構文エラー、UTF-8 でない入力、空文書、複数文書、ルートが写像でない。
  Syntax,
  /// 入力が 1 MiB を超える、またはノード数が上限を超える。
  TooLarge,
  /// アンカーまたはエイリアスを使用している（Billion Laughs 防止のため全面禁止）。
  AliasForbidden,
  /// YAML タグ（`!!str` など）を使用している。
  TagForbidden,
  /// ネスト深さが上限を超える。
  DepthExceeded,
  /// 同一写像内でキーが重複している。
  DuplicateKey,
  /// スキーマにない未知キーがある。
  UnknownField,
  /// 必須フィールドがない。
  MissingField,
  /// 型が一致しない（暗黙変換は行わない）。
  TypeMismatch,
  /// 数値が許容範囲外である。
  OutOfRange,
  /// 列挙外の文字列である。
  InvalidEnum,
  /// 文字列の形式が不正である（空文字、NUL、識別子・パス・IP の形式違反など）。
  InvalidFormat,
  /// 安全上の理由で禁止された値である（`wal_mode: false`、非ループバックの Webhook など）。
  ForbiddenValue,
  /// 必須の配列が空である。
  EmptyCollection,
  /// 複数フィールド間の整合条件に違反している。
  Inconsistent,
  /// `webhook.port` と `metrics.port` が衝突している。
  PortConflict,
  /// `repositories[].repo` が重複している。
  DuplicateRepo,
  /// `repositories[].orca_repo_id` が重複している。
  DuplicateOrcaRepoId,
  /// 正規化後の `repositories[].local_clone_path` が重複している。
  DuplicateClonePath,
  /// `forbidden_models` のグロブ構文が不正である。
  InvalidGlob,
  /// `allowed_models` の要素が `forbidden_models` のパターンに一致した。
  ForbiddenModel,
  /// 参照先の環境変数が設定されていない。
  EnvVarUnset,
  /// 再読込でデーモン再起動が必要なフィールドが変更された。
  RestartRequired,
  /// 再読込で `Busy` ワーカーが残るリポジトリを削除しようとした。
  RepoRemovalBusy,
  /// 再読込で `max_workers` を現行 `Busy` 数未満へ縮小しようとした。
  ShrinkBelowBusy,
  /// 正規化した `daemon.work_dir` に `/worksteal.sock` を足したパスが macOS の `AF_UNIX` 上限 103 バイトを超える。
  SocketPathTooLong,
}

impl ConfigErrorCode {
  /// 全変種（`NAMES` と同じ順）。
  pub(crate) const ALL: [Self; 26] = [
    Self::Syntax,
    Self::TooLarge,
    Self::AliasForbidden,
    Self::TagForbidden,
    Self::DepthExceeded,
    Self::DuplicateKey,
    Self::UnknownField,
    Self::MissingField,
    Self::TypeMismatch,
    Self::OutOfRange,
    Self::InvalidEnum,
    Self::InvalidFormat,
    Self::ForbiddenValue,
    Self::EmptyCollection,
    Self::Inconsistent,
    Self::PortConflict,
    Self::DuplicateRepo,
    Self::DuplicateOrcaRepoId,
    Self::DuplicateClonePath,
    Self::InvalidGlob,
    Self::ForbiddenModel,
    Self::EnvVarUnset,
    Self::RestartRequired,
    Self::RepoRemovalBusy,
    Self::ShrinkBelowBusy,
    Self::SocketPathTooLong,
  ];

  /// `CFG_*` 形式の識別子から復元する。
  pub(crate) fn from_name(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|code| code.as_str() == name)
  }

  /// 標準エラーやログへ出力する `CFG_*` 形式の識別子を返す。
  pub const fn as_str(self) -> &'static str {
    NAMES[self as usize]
  }
}

impl fmt::Display for ConfigErrorCode {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

#[cfg(test)]
mod tests {
  use super::ConfigErrorCode;

  #[test]
  fn every_code_name_is_the_screaming_snake_case_of_its_variant() {
    for code in ConfigErrorCode::ALL {
      let mut expected = String::from("CFG");
      for c in format!("{code:?}").chars() {
        if c.is_ascii_uppercase() {
          expected.push('_');
        }
        expected.push(c.to_ascii_uppercase());
      }
      assert_eq!(code.as_str(), expected);
    }
  }
}

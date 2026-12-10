//! `owner/repo` 形式の GitHub リポジトリ名。

use core::fmt;

use super::IdError;

/// 検証済みの `owner/repo`（各部は空でない `[A-Za-z0-9._-]`）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoId(String);

impl RepoId {
  /// `owner/repo` 形式を検証する。
  pub fn parse(text: &str) -> Result<Self, IdError> {
    let part_ok =
      |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    match text.split_once('/') {
      | Some((owner, repo)) if part_ok(owner) && part_ok(repo) => Ok(Self(text.to_string())),
      | _ => Err(IdError::InvalidRepoId),
    }
  }

  /// 文字列表現を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for RepoId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

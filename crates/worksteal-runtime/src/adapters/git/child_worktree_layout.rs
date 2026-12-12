//! リポジトリごとの子作業ツリーの置き場と命名（Git と Orca の両アダプタが同じ計画から同じパスを導く）。

use worksteal_domain::FencingEpoch;

use crate::{PortError, PortErrorKind, TaskUlid, WorktreePath};

const MAX_PREFIX_LEN: usize = 32;
const ULID_TAIL: usize = 8;

/// リポジトリの主クローン・子作業ツリーの親ディレクトリ・名前の接頭辞。
///
/// 子作業ツリーの名前（＝ブランチ名＝ディレクトリ名）は `<prefix>-<ULID 下位 8 文字の小文字>-e<epoch>` で、
/// 同じタスクとエポックからは常に同じ名前になる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildWorktreeLayout {
  clone: WorktreePath,
  child_root: WorktreePath,
  prefix: String,
}

impl ChildWorktreeLayout {
  /// 接頭辞が `[a-z0-9_-]{1,32}` で、先頭が `-` でないことを検証する（ブランチ名がオプションに見えないように）。
  pub fn new(clone: WorktreePath, child_root: WorktreePath, prefix: &str) -> Result<Self, PortError> {
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-';
    let valid =
      prefix.len() <= MAX_PREFIX_LEN && prefix.bytes().next().is_some_and(|b| b != b'-') && prefix.bytes().all(allowed);
    if !valid {
      return Err(PortError::new(
        PortErrorKind::Rejected,
        "child worktree prefix must match [a-z0-9_][a-z0-9_-]{0,31}",
      ));
    }
    Ok(Self { clone, child_root, prefix: prefix.to_string() })
  }

  /// 主クローンのパス。
  pub const fn clone_path(&self) -> &WorktreePath {
    &self.clone
  }

  /// 子作業ツリーを置く（検査を許す）親ディレクトリ。
  pub const fn child_root(&self) -> &WorktreePath {
    &self.child_root
  }

  /// 子作業ツリーの名前（ブランチ名を兼ねる）。
  pub fn child_name(&self, task: &TaskUlid, epoch: FencingEpoch) -> String {
    format!("{}{}", self.prefix, Self::task_suffix(task, epoch))
  }

  pub(super) fn task_suffix(task: &TaskUlid, epoch: FencingEpoch) -> String {
    let ulid = task.as_str();
    let tail = ulid.get(ulid.len().saturating_sub(ULID_TAIL)..).unwrap_or(ulid).to_ascii_lowercase();
    format!("-{tail}-e{}", epoch.get())
  }

  /// 子作業ツリーのパス。
  pub fn child_path(&self, task: &TaskUlid, epoch: FencingEpoch) -> Result<WorktreePath, PortError> {
    self
      .child_root
      .child(&self.child_name(task, epoch))
      .map_err(|e| PortError::new(PortErrorKind::Malformed, &e.to_string()))
  }
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use worksteal_domain::FencingEpoch;

  use super::ChildWorktreeLayout;
  use crate::{TaskUlid, WorktreePath};

  fn path(text: &str) -> WorktreePath {
    WorktreePath::parse(Path::new(text)).expect("absolute")
  }

  #[test]
  fn same_plan_gives_the_same_name_and_path() {
    let layout = ChildWorktreeLayout::new(path("/r/clone"), path("/r/ws"), "ws-steal").expect("layout");
    let task = TaskUlid::parse("01ARZ3NDEKTSV4RRFFQ69G5FAV").expect("ulid");
    let epoch = FencingEpoch::new(3).expect("epoch");
    assert_eq!(layout.child_name(&task, epoch), "ws-steal-q69g5fav-e3");
    assert_eq!(layout.child_path(&task, epoch).expect("path").as_path(), Path::new("/r/ws/ws-steal-q69g5fav-e3"));
  }

  #[test]
  fn rejects_prefixes_that_could_become_options_or_paths() {
    assert!(ChildWorktreeLayout::new(path("/c"), path("/w"), "_team").is_ok(), "the config schema accepts `_team`");
    for bad in ["", "-x", "a/b", "A", "a..b", &"a".repeat(33)] {
      assert!(ChildWorktreeLayout::new(path("/c"), path("/w"), bad).is_err(), "{bad:?}");
    }
  }
}

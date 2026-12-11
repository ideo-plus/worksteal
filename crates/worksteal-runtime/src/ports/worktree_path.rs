//! 作業ツリーの絶対パス。

use std::path::{Component, Path, PathBuf};

use super::BoundaryValueError;

/// `..` と NUL を含まない作業ツリーの絶対パス。
///
/// 型が保証するのは形だけで、`local_clone_path` や `child_worktree_prefix` の配下であることは保証しない。
/// 配下の検証は、設定を持つ核とアダプタの境界の責務であり、そこで `within` を使う。
/// シンボリックリンクは解決しない。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorktreePath(PathBuf);

impl WorktreePath {
  /// 絶対パスで、`..` 成分と NUL を含まないことを検証する。
  pub fn parse(path: &Path) -> Result<Self, BoundaryValueError> {
    let has_nul = path.as_os_str().as_encoded_bytes().contains(&0);
    let has_parent = path.components().any(|c| c == Component::ParentDir);
    if path.is_absolute() && !has_nul && !has_parent {
      Ok(Self(path.to_path_buf()))
    } else {
      Err(BoundaryValueError::InvalidWorktreePath)
    }
  }

  /// 直下の子のパスを作る。`name` が 1 成分の通常の名前でなければ失敗する。
  pub fn child(&self, name: &str) -> Result<Self, BoundaryValueError> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
      | (Some(Component::Normal(_)), None) => Self::parse(&self.0.join(name)),
      | _ => Err(BoundaryValueError::InvalidWorktreePath),
    }
  }

  /// `root` の配下（`root` 自身を含む）か。文字列の接頭辞ではなく成分単位で比べる。
  pub fn within(&self, root: &Path) -> bool {
    self.0.starts_with(root)
  }

  /// パスを借用する。
  pub fn as_path(&self) -> &Path {
    &self.0
  }
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use super::WorktreePath;

  #[test]
  fn accepts_absolute_and_rejects_relative_parent_and_nul() {
    assert!(WorktreePath::parse(Path::new("/work/repo/child-1")).is_ok());
    for bad in ["relative/x", "/work/../etc", "/work/a\0b", ""] {
      assert!(WorktreePath::parse(Path::new(bad)).is_err(), "{bad:?}");
    }
  }

  #[test]
  fn child_accepts_one_normal_component_only() {
    let root = WorktreePath::parse(Path::new("/work")).expect("absolute");
    assert_eq!(root.child("c1").expect("normal").as_path(), Path::new("/work/c1"));
    for bad in ["..", "a/b", "/abs", "", "."] {
      assert!(root.child(bad).is_err(), "{bad:?}");
    }
  }

  #[test]
  fn within_compares_whole_components() {
    let child = WorktreePath::parse(Path::new("/a/b/c1")).expect("absolute");
    assert!(child.within(Path::new("/a/b")));
    assert!(child.within(Path::new("/a/b/")));
    assert!(child.within(Path::new("/a/b/c1")));
    let sibling = WorktreePath::parse(Path::new("/a/b-extra/c1")).expect("absolute");
    assert!(!sibling.within(Path::new("/a/b")));
    assert!(!child.within(Path::new("/a/b/c")));
    assert!(!child.within(Path::new("/x")));
  }
}

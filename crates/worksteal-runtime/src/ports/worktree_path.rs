//! 作業ツリーの絶対パス。

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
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

  /// 保存用の文字列。UTF-8 のパスはそのまま、それ以外は `bytes:` に続けてバイト列を 16 進で書く
  /// （絶対パスは `/` で始まるので、接頭辞と区別できる）。`from_stored` で同じバイト列に戻る。
  pub fn to_stored(&self) -> String {
    match self.0.to_str() {
      | Some(text) => text.to_string(),
      | None => {
        let hex: String = self.0.as_os_str().as_bytes().iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{STORED_BYTES_PREFIX}{hex}")
      },
    }
  }

  /// `to_stored` の逆。形が壊れていれば失敗する。
  pub fn from_stored(text: &str) -> Result<Self, BoundaryValueError> {
    let Some(hex) = text.strip_prefix(STORED_BYTES_PREFIX) else { return Self::parse(Path::new(text)) };
    let bytes = decode_hex(hex).ok_or(BoundaryValueError::InvalidWorktreePath)?;
    Self::parse(Path::new(OsStr::from_bytes(&bytes)))
  }
}

/// UTF-8 でないパスの保存形式の接頭辞。
const STORED_BYTES_PREFIX: &str = "bytes:";

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
  if !hex.len().is_multiple_of(2) {
    return None;
  }
  (0..hex.len()).step_by(2).map(|i| hex.get(i..i + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok())).collect()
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

  #[test]
  fn stored_text_round_trips_utf8_and_non_utf8_paths() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let plain = WorktreePath::parse(Path::new("/tmp/worktree-a")).expect("utf8");
    assert_eq!(plain.to_stored(), "/tmp/worktree-a", "UTF-8 paths are stored unchanged");
    let raw = WorktreePath::parse(Path::new(OsStr::from_bytes(b"/tmp/worktree-\xFF"))).expect("non-utf8");
    let stored = raw.to_stored();
    assert_eq!(WorktreePath::from_stored(&stored).expect("decode"), raw, "{stored}");
    assert_eq!(WorktreePath::from_stored("/tmp/worktree-a").expect("decode"), plain);
    for bad in ["bytes:2f7", "bytes:zz", "bytes:", "relative"] {
      assert!(WorktreePath::from_stored(bad).is_err(), "{bad}");
    }
  }
}

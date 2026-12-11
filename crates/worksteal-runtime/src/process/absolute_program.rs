//! 絶対パスで固定した実行ファイル。

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

use super::ProgramError;

/// 絶対パスで固定した実行ファイル。子プロセスの起動時には `PATH` を引かない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbsoluteProgram(PathBuf);

impl AbsoluteProgram {
  /// 絶対パスで、`..` 成分と NUL を含まないことを検証する（存在は確かめない）。
  pub fn new(path: &Path) -> Result<Self, ProgramError> {
    let has_nul = path.as_os_str().as_encoded_bytes().contains(&0);
    let has_parent = path.components().any(|c| c == Component::ParentDir);
    if path.is_absolute() && !has_nul && !has_parent {
      Ok(Self(path.to_path_buf()))
    } else {
      Err(ProgramError::NotAbsolute)
    }
  }

  /// 素の名前を検索パス（`PATH` 形式）から引き、最初に見つかった実行可能ファイルで固定する。
  /// 相対ディレクトリの項目は飛ばす。起動時に 1 回だけ呼び、結果を保持する。
  pub fn resolve(name: &str, search_path: &OsStr) -> Result<Self, ProgramError> {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
      return Err(ProgramError::NotBareName);
    }
    std::env::split_paths(search_path)
      .filter(|dir| dir.is_absolute())
      .map(|dir| dir.join(name))
      .find(|candidate| is_executable_file(candidate))
      .map_or(Err(ProgramError::NotFound), |found| Self::new(&found))
  }

  /// パスを借用する。
  pub fn as_path(&self) -> &Path {
    &self.0
  }
}

fn is_executable_file(path: &Path) -> bool {
  path.metadata().is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
  use std::ffi::OsStr;
  use std::path::Path;

  use super::{AbsoluteProgram, ProgramError};

  #[test]
  fn new_rejects_relative_and_parent_paths() {
    assert!(AbsoluteProgram::new(Path::new("/bin/sh")).is_ok());
    for bad in ["sh", "./sh", "/bin/../bin/sh"] {
      assert_eq!(AbsoluteProgram::new(Path::new(bad)), Err(ProgramError::NotAbsolute), "{bad}");
    }
  }

  #[test]
  fn resolve_finds_first_executable_and_skips_relative_entries() {
    let found = AbsoluteProgram::resolve("sh", OsStr::new("relative:/nonexistent:/bin:/usr/bin")).expect("sh exists");
    assert_eq!(found.as_path(), Path::new("/bin/sh"));
    assert_eq!(AbsoluteProgram::resolve("sh", OsStr::new("bin")), Err(ProgramError::NotFound));
    assert_eq!(AbsoluteProgram::resolve("no-such-program-xyz", OsStr::new("/bin")), Err(ProgramError::NotFound));
    assert_eq!(AbsoluteProgram::resolve("bin/sh", OsStr::new("/")), Err(ProgramError::NotBareName));
  }
}

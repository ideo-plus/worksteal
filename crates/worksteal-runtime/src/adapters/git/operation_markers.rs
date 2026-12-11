//! 進行中の Git 操作の印（`index.lock`・merge・rebase・cherry-pick・revert・bisect・sequencer）。

use std::io;
use std::path::Path;

use crate::{PortError, PortErrorKind};

/// 作業ツリーの進行中の操作の印。`symlink_metadata` で存在を調べ、`NotFound` 以外の失敗は「ある」に倒す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationMarkers {
  /// `index.lock` がある（S2 の否定）。
  pub index_lock: bool,
  /// merge・rebase・cherry-pick・revert・bisect・sequencer のどれかが進行中（S3 の否定）。
  pub in_progress: bool,
}

impl OperationMarkers {
  /// `git rev-parse --git-path` に渡す印の名前（先頭が `index.lock`）。
  pub const GIT_PATHS: [&str; 8] = [
    "index.lock",
    "MERGE_HEAD",
    "rebase-merge",
    "rebase-apply",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "sequencer",
  ];

  /// `rev-parse --path-format=absolute --git-path …` の出力（`GIT_PATHS` と同じ順の絶対パス 8 行）から印を調べる。
  /// 行数が違う、絶対パスでない、名前が対応しない行は `Malformed`。
  pub fn from_git_paths(stdout: &str) -> Result<Self, PortError> {
    let lines: Vec<&str> = stdout.split('\n').filter(|line| !line.is_empty()).collect();
    if lines.len() != Self::GIT_PATHS.len() {
      return Err(malformed("expected one path per marker"));
    }
    let mut present = [false; 8];
    for ((line, marker), slot) in lines.iter().zip(Self::GIT_PATHS).zip(present.iter_mut()) {
      let path = Path::new(line);
      if !path.is_absolute() || !path.ends_with(marker) {
        return Err(malformed("marker path does not match"));
      }
      *slot = exists(path);
    }
    let [index_lock, rest @ ..] = present;
    Ok(Self { index_lock, in_progress: rest.iter().any(|p| *p) })
  }
}

fn exists(path: &Path) -> bool {
  match std::fs::symlink_metadata(path) {
    | Ok(_) => true,
    | Err(error) => error.kind() != io::ErrorKind::NotFound,
  }
}

fn malformed(why: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("git rev-parse --git-path: {why}"))
}

#[cfg(test)]
mod tests {
  use std::fs;

  use super::OperationMarkers;

  fn listing(dir: &std::path::Path) -> String {
    OperationMarkers::GIT_PATHS.iter().map(|m| format!("{}\n", dir.join(m).display())).collect()
  }

  #[test]
  fn reports_index_lock_and_operations_separately() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clean = OperationMarkers::from_git_paths(&listing(dir.path())).expect("markers");
    assert_eq!(clean, OperationMarkers { index_lock: false, in_progress: false });
    fs::write(dir.path().join("index.lock"), "").expect("lock");
    let locked = OperationMarkers::from_git_paths(&listing(dir.path())).expect("markers");
    assert_eq!(locked, OperationMarkers { index_lock: true, in_progress: false });
    fs::remove_file(dir.path().join("index.lock")).expect("unlock");
    fs::create_dir(dir.path().join("sequencer")).expect("sequencer");
    let busy = OperationMarkers::from_git_paths(&listing(dir.path())).expect("markers");
    assert_eq!(busy, OperationMarkers { index_lock: false, in_progress: true });
  }

  #[test]
  fn git_paths_are_the_eight_c2_markers_in_order() {
    assert_eq!(
      OperationMarkers::GIT_PATHS,
      [
        "index.lock",
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "BISECT_LOG",
        "sequencer",
      ]
    );
  }

  #[test]
  fn rejects_wrong_shapes() {
    assert!(OperationMarkers::from_git_paths("").is_err());
    let relative: String = OperationMarkers::GIT_PATHS.iter().map(|m| format!("{m}\n")).collect();
    assert!(OperationMarkers::from_git_paths(&relative).is_err());
    let swapped = listing(std::path::Path::new("/g")).replace("/g/index.lock", "/g/MERGE_HEAD");
    assert!(OperationMarkers::from_git_paths(&swapped).is_err());
  }
}

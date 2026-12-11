//! 多重起動を防ぐ排他ロック（`{work_dir}/worksteal.lock` の `flock` 相当。`unsafe` を使わず標準ライブラリで取る）。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const LOCK_FILE: &str = "worksteal.lock";

/// 保持している間だけ有効なロック。落とすとカーネルが解放する（プロセスが落ちても残らない）。
#[derive(Debug)]
pub struct InstanceLock {
  _file: File,
  path: PathBuf,
}

impl InstanceLock {
  /// `dir`（制御ソケットの置き場）のロックを取る。ほかのデーモンが持っていれば `WouldBlock`。
  pub fn acquire(dir: &Path) -> io::Result<Self> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let path = dir.join(LOCK_FILE);
    let file = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&path)?;
    match file.try_lock() {
      | Ok(()) => Ok(Self { _file: file, path }),
      | Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      | Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
  }

  /// ロックのファイル。
  pub fn path(&self) -> &Path {
    &self.path
  }
}

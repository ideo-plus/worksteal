//! 多重起動を防ぐ排他ロック（制御ソケットと同じ置き場の `worksteal.lock`、`--dry-run` は
//! `worksteal.dry-run.lock`。`flock` 相当を `unsafe` を使わず標準ライブラリで取る）。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::{ControlSocketServer, SocketPath};

/// 保持している間だけ有効なロック。落とすとカーネルが解放する（プロセスが落ちても残らない）。
#[derive(Debug)]
pub struct InstanceLock {
  _file: File,
  path: PathBuf,
}

impl InstanceLock {
  /// `socket` と同じモードのロックを取る。置き場の検査（シンボリックリンクでない 0700 のディレクトリ、所有者が
  /// 自分）をロックのファイルを作る前後で行う。ほかのデーモンが持っていれば `WouldBlock`。
  pub fn acquire(socket: &SocketPath) -> io::Result<Self> {
    let dir = socket.dir();
    ControlSocketServer::prepare_dir(dir)?;
    let path = socket.lock_path();
    let file = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&path)?;
    ControlSocketServer::ensure_owned_by(dir, &file.metadata()?)?;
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

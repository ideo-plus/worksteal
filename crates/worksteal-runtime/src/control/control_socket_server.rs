//! 制御ソケットの受信口（`{work_dir}/worksteal.sock`、1 接続ずつ逐次に処理する）。

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};

use super::{ControlErrorCode, ControlFrame, ControlRequest, ControlResponse, SocketPath};

const DIR_MODE: u32 = 0o700;
const SOCKET_MODE: u32 = 0o600;

/// 受信口。`bind` の前提は `InstanceLock` を持っていること（古いソケットを消してよいのはそのときだけ）。
#[derive(Debug)]
pub struct ControlSocketServer {
  listener: UnixListener,
  path: SocketPath,
}

impl ControlSocketServer {
  /// 置き場のディレクトリを 0700 で作り（既存なら所有者以外に権限がないことを確かめ）、古いソケットが残っていれば
  /// 接続を試して応答がなければ消し、bind してソケットを 0600 にする。生きたデーモンがいれば `AddrInUse`。
  pub fn bind(path: &SocketPath) -> io::Result<Self> {
    let dir = path.dir();
    if dir.exists() {
      let mode = fs::metadata(dir)?.permissions().mode();
      if mode & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "work_dir must not be accessible by others"));
      }
    } else {
      DirBuilder::new().recursive(true).mode(DIR_MODE).create(dir)?;
    }
    if fs::symlink_metadata(path.as_path()).is_ok() {
      if UnixStream::connect(path.as_path()).is_ok() {
        return Err(io::Error::from(io::ErrorKind::AddrInUse));
      }
      fs::remove_file(path.as_path())?;
    }
    let listener = UnixListener::bind(path.as_path())?;
    fs::set_permissions(path.as_path(), fs::Permissions::from_mode(SOCKET_MODE))?;
    Ok(Self { listener, path: path.clone() })
  }

  /// ソケットの場所。
  pub const fn path(&self) -> &SocketPath {
    &self.path
  }

  /// 接続を 1 つ受け、要求 1 行を読んでデコードし、`respond` の応答を書いて閉じる。期限切れ・改行前の切断は
  /// 応答せずに閉じ、64 KiB を超えた行は `MalformedRequest` を返す。受け付け自体の失敗だけを `Err` で返す。
  pub fn serve_one<F>(&self, respond: F) -> io::Result<()>
  where
    F: FnOnce(Result<ControlRequest, (Option<String>, ControlErrorCode)>) -> ControlResponse,
  {
    let (mut stream, _) = self.listener.accept()?;
    let decoded = match ControlFrame::read_line(&mut stream, ControlFrame::READ_DEADLINE) {
      | Ok(line) => ControlRequest::decode(&line),
      | Err(error) if error.kind() == io::ErrorKind::InvalidData => Err((None, ControlErrorCode::MalformedRequest)),
      | Err(_) => return Ok(()),
    };
    let response = respond(decoded);
    let _ = ControlFrame::write_line(&mut stream, &response.encode(), ControlFrame::READ_DEADLINE);
    Ok(())
  }

  /// 受付を止めた後にソケットのファイルを消す（停止の手順の最後）。
  pub fn remove(self) -> io::Result<()> {
    drop(self.listener);
    match fs::remove_file(self.path.as_path()) {
      | Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
      | _ => Ok(()),
    }
  }
}

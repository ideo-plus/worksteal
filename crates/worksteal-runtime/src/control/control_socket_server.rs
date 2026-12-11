//! 制御ソケットの受信口（`{work_dir}/worksteal.sock`、1 接続ずつ逐次に処理する）。

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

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
  /// ソケットの置き場を確かめる。なければ 0700 で作る。あれば、シンボリックリンクでない実ディレクトリで、
  /// 所有者以外に権限がないこと（`mode & 0o077 == 0`）を求める。所有者の照合は、自分が作ったファイルの
  /// `uid` と比べる `ensure_owned_by` で行う（`unsafe` の `getuid` を使わない）。
  pub fn prepare_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
      | Err(error) if error.kind() == io::ErrorKind::NotFound => {
        DirBuilder::new().recursive(true).mode(DIR_MODE).create(dir)
      },
      | Err(error) => Err(error),
      | Ok(meta) if !meta.file_type().is_dir() => {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "work_dir must be a directory, not a symlink"))
      },
      | Ok(meta) if meta.permissions().mode() & 0o077 != 0 => {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "work_dir must not be accessible by others"))
      },
      | Ok(_) => Ok(()),
    }
  }

  /// `dir` の所有者が、自分が今作った `own` の所有者（＝このプロセスの実効ユーザー）と同じであることを確かめる。
  pub fn ensure_owned_by(dir: &Path, own: &fs::Metadata) -> io::Result<()> {
    if fs::symlink_metadata(dir)?.uid() == own.uid() {
      return Ok(());
    }
    Err(io::Error::new(io::ErrorKind::PermissionDenied, "work_dir is owned by another user"))
  }

  /// 置き場を確かめ（`prepare_dir`）、古いソケットが残っていれば接続を試して応答がなければ消し、bind して
  /// ソケットを 0600 にする。生きたデーモンがいれば `AddrInUse`、ソケット以外のファイルがあれば `AlreadyExists`
  /// （消さない）。
  pub fn bind(path: &SocketPath) -> io::Result<Self> {
    let dir = path.dir();
    Self::prepare_dir(dir)?;
    if let Ok(meta) = fs::symlink_metadata(path.as_path()) {
      if !meta.file_type().is_socket() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a non-socket file occupies the socket path"));
      }
      if UnixStream::connect(path.as_path()).is_ok() {
        return Err(io::Error::from(io::ErrorKind::AddrInUse));
      }
      fs::remove_file(path.as_path())?;
    }
    let listener = UnixListener::bind(path.as_path())?;
    let server = Self { listener, path: path.clone() };
    let owned = fs::symlink_metadata(path.as_path()).and_then(|own| Self::ensure_owned_by(dir, &own));
    if let Err(error) = owned {
      let _ = server.remove();
      return Err(error);
    }
    fs::set_permissions(path.as_path(), fs::Permissions::from_mode(SOCKET_MODE))?;
    Ok(server)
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

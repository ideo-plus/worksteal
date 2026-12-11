//! 制御ソケットの場所（`{daemon.work_dir}/worksteal.sock`）と macOS の `AF_UNIX` の長さ上限。

use std::path::{Path, PathBuf};

use crate::config::normalize_path;

/// 正規化した `work_dir` の下の `worksteal.sock`。長さが上限以下であることを型で保証する。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SocketPath {
  path: PathBuf,
}

impl SocketPath {
  /// ソケットのファイル名。
  pub const FILE_NAME: &'static str = "worksteal.sock";
  /// macOS の `sockaddr_un.sun_path` に入るバイト数（終端 NUL を除く）。
  pub const MAX_BYTES: usize = 103;

  /// `work_dir` を字句的に正規化（重複 `/`・`.`・末尾 `/` を畳む。`..` は畳まない）し、`/worksteal.sock` を足す。
  /// 上限を超えたら、そのときのバイト数を返す。
  pub fn for_work_dir(work_dir: &str) -> Result<Self, usize> {
    let dir = normalize_path(work_dir, false);
    let joined =
      if dir.ends_with('/') { format!("{dir}{}", Self::FILE_NAME) } else { format!("{dir}/{}", Self::FILE_NAME) };
    if joined.len() > Self::MAX_BYTES {
      return Err(joined.len());
    }
    Ok(Self { path: PathBuf::from(joined) })
  }

  /// 任意の場所のソケット（`--socket` で渡されたもの。長さは同じ上限で検査する）。
  pub fn explicit(path: &Path) -> Result<Self, usize> {
    let len = path.as_os_str().len();
    if len > Self::MAX_BYTES || len == 0 {
      return Err(len);
    }
    Ok(Self { path: path.to_path_buf() })
  }

  /// パス。
  pub fn as_path(&self) -> &Path {
    &self.path
  }

  /// ソケットを置くディレクトリ。
  pub fn dir(&self) -> &Path {
    self.path.parent().unwrap_or_else(|| Path::new("/"))
  }
}

#[cfg(test)]
mod tests {
  use super::SocketPath;

  #[test]
  fn socket_path_is_normalized_and_bounded_at_103_bytes() {
    let ok = SocketPath::for_work_dir("/var//lib/./worksteal/").expect("short");
    assert_eq!(ok.as_path().to_str(), Some("/var/lib/worksteal/worksteal.sock"));
    let exact = format!("/{}", "a".repeat(SocketPath::MAX_BYTES - 1 - 15));
    assert_eq!(SocketPath::for_work_dir(&exact).map(|p| p.as_path().as_os_str().len()), Ok(103));
    let over = format!("{exact}b");
    assert_eq!(SocketPath::for_work_dir(&over), Err(104));
    assert_eq!(
      SocketPath::for_work_dir("/"),
      Ok(SocketPath::explicit(std::path::Path::new("/worksteal.sock")).expect("root"))
    );
  }
}

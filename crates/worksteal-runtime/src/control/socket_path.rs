//! 制御ソケットの場所（本番は `{daemon.work_dir}/worksteal.sock`、観測モードは `worksteal.observe.sock`、`--dry-run` は
//! `worksteal.dry-run.sock`）と macOS の `AF_UNIX` の長さ上限。

use std::path::{Path, PathBuf};

use crate::DaemonEffects;
use crate::config::normalize_path;

/// 正規化した `work_dir` の下のソケット。長さが上限以下であることを型で保証する。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SocketPath {
  path: PathBuf,
}

impl SocketPath {
  /// 本番のソケットのファイル名。
  pub const FILE_NAME: &'static str = "worksteal.sock";
  /// `--dry-run` のソケットのファイル名（本番のソケット・ロックと取り合わない。長さの検査はこちらで行う）。
  pub const DRY_RUN_FILE_NAME: &'static str = "worksteal.dry-run.sock";
  /// 観測モードのソケットのファイル名（`DRY_RUN_FILE_NAME` より短い）。
  pub const OBSERVE_FILE_NAME: &'static str = "worksteal.observe.sock";
  /// macOS の `sockaddr_un.sun_path` に入るバイト数（終端 NUL を除く）。
  pub const MAX_BYTES: usize = 103;

  /// `work_dir` を字句的に正規化（重複 `/`・`.`・末尾 `/` を畳む。`..` は畳まない）し、`/worksteal.sock` を足す。
  /// 長さは長い方の `/worksteal.dry-run.sock` で検査し（どちらのモードでも bind できる）、超えたらそのバイト数を返す。
  pub fn for_work_dir(work_dir: &str) -> Result<Self, usize> {
    Self::in_work_dir(work_dir, Self::FILE_NAME)
  }

  /// 副作用の段階ごとのソケット（本番・観測モード・dry-run で別名。互いのロックを取り合わない）。長さの検査は
  /// `for_work_dir` と同じ。
  pub fn for_effects(work_dir: &str, effects: DaemonEffects) -> Result<Self, usize> {
    let name = match effects {
      | DaemonEffects::Production => Self::FILE_NAME,
      | DaemonEffects::Observe => Self::OBSERVE_FILE_NAME,
      | DaemonEffects::DryRun => Self::DRY_RUN_FILE_NAME,
    };
    Self::in_work_dir(work_dir, name)
  }

  fn in_work_dir(work_dir: &str, name: &str) -> Result<Self, usize> {
    let dir = normalize_path(work_dir, false);
    let join = |file: &str| if dir.ends_with('/') { format!("{dir}{file}") } else { format!("{dir}/{file}") };
    let longest = join(Self::DRY_RUN_FILE_NAME);
    if longest.len() > Self::MAX_BYTES {
      return Err(longest.len());
    }
    Ok(Self { path: PathBuf::from(join(name)) })
  }

  /// 同じモードのデーモンの多重起動を防ぐロックのファイル（`.sock` を `.lock` にした名前）。
  pub fn lock_path(&self) -> PathBuf {
    self.path.with_extension("lock")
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
  use crate::DaemonEffects;

  #[test]
  fn socket_path_is_normalized_and_bounded_at_103_bytes() {
    let ok = SocketPath::for_work_dir("/var//lib/./worksteal/").expect("short");
    assert_eq!(ok.as_path().to_str(), Some("/var/lib/worksteal/worksteal.sock"));
    assert_eq!(ok.lock_path().to_str(), Some("/var/lib/worksteal/worksteal.lock"));
    let dry = SocketPath::for_effects("/var/lib/worksteal", DaemonEffects::DryRun).expect("short");
    assert_eq!(dry.as_path().to_str(), Some("/var/lib/worksteal/worksteal.dry-run.sock"));
    assert_eq!(dry.lock_path().to_str(), Some("/var/lib/worksteal/worksteal.dry-run.lock"));
    let exact = format!("/{}", "a".repeat(SocketPath::MAX_BYTES - 1 - 23));
    assert_eq!(SocketPath::for_effects(&exact, DaemonEffects::DryRun).map(|p| p.as_path().as_os_str().len()), Ok(103));
    assert_eq!(SocketPath::for_work_dir(&exact).map(|p| p.as_path().as_os_str().len()), Ok(95));
    let over = format!("{exact}b");
    assert_eq!(SocketPath::for_work_dir(&over), Err(104));
    assert_eq!(SocketPath::for_effects(&over, DaemonEffects::DryRun), Err(104));
    assert_eq!(
      SocketPath::for_work_dir("/"),
      Ok(SocketPath::explicit(std::path::Path::new("/worksteal.sock")).expect("root"))
    );
  }
}

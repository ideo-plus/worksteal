//! SQLite が最初のページを読む前に、本体のない WAL を検出する。

use std::{
  fs, io,
  os::unix::fs::OpenOptionsExt,
  path::{Path, PathBuf},
};

use rusqlite::{Connection, FileControl, OpenFlags};

use super::StoreError;

/// 本体がなければ None。空または欠落した本体に非空の WAL が伴う場合は保全して拒否する。
pub(super) fn main_length(path: &Path) -> Result<Option<u64>, StoreError> {
  let length = file_length(path)?;
  if length.unwrap_or(0) == 0 {
    check_wal_through_links(path)?;
  }
  Ok(length)
}

/// 本体がまだ無い（作られていない）なら真。空でない WAL だけが残る状態は `IncompleteWal`、リンクはあるのに
/// 先が無い（宙ぶらりんのリンク）状態は誤り。空の `-wal`・`-shm` だけが残る状態は無いものとみなす。
pub(super) fn is_absent(path: &Path) -> Result<bool, StoreError> {
  if main_length(path)?.is_some() {
    return Ok(false);
  }
  match fs::symlink_metadata(path) {
    | Ok(_) => Err(StoreError::Io(io::Error::new(io::ErrorKind::NotFound, "the database symlink has no target"))),
    | Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
    | Err(error) => Err(StoreError::Io(error)),
  }
}

/// 本体が未作成なら、残存 WAL とリンク循環を検査したうえで実体先を排他作成し `true` を返す。
pub(super) fn create_missing(path: &Path) -> Result<bool, StoreError> {
  if file_length(path)?.is_some() {
    return Ok(false);
  }
  let target = check_wal_through_links(path)?;
  fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(target).map_err(StoreError::Io)?;
  Ok(true)
}

/// 本体が欠落しても末尾のリンクは読める。SQLite が実体名で残す WAL と、元の名前の WAL を保全する。
fn check_wal_through_links(path: &Path) -> Result<PathBuf, StoreError> {
  let mut current = path.to_owned();
  // 同梱 SQLite の SQLITE_MAX_SYMLINKS と同じ上限。検査中にリンクが変化しても有限回で止める。
  for _ in 0..=100 {
    let mut wal = current.as_os_str().to_owned();
    wal.push("-wal");
    if file_length(Path::new(&wal))?.unwrap_or(0) != 0 {
      return Err(StoreError::IncompleteWal);
    }
    match fs::read_link(&current) {
      | Ok(target) => current = current.with_file_name(target),
      | Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidInput) => {
        return Ok(current);
      },
      | Err(error) => return Err(StoreError::Io(error)),
    }
  }
  Err(StoreError::Io(io::Error::other("too many database symlinks")))
}

fn file_length(path: &Path) -> Result<Option<u64>, StoreError> {
  match fs::metadata(path) {
    | Ok(metadata) => Ok(Some(metadata.len())),
    | Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
    | Err(error) => Err(StoreError::Io(error)),
  }
}

pub(super) fn connect(path: &Path, access: OpenFlags) -> Result<Connection, StoreError> {
  Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX).or_else(|error| {
    // 本体欠落への差し替えは CREATE なしの open 自体が失敗する。残存 WAL を診断する。
    main_length(path)?;
    Err(StoreError::Sqlite(error))
  })
}

/// sqlite3_open_v2 の後、PRAGMA・トランザクションより先に実際の本体と WAL を検査する。
pub(super) fn verify_open_file(connection: &Connection, path: &Path) -> Result<(), StoreError> {
  // SQLite が解決した名前でサイドカーを探す。非 UTF-8 のファイル名では OS で解決する。
  let full_path = match connection.path() {
    | Some(name) => std::path::PathBuf::from(name),
    | None => fs::canonicalize(path).map_err(StoreError::Io)?,
  };
  main_length(&full_path)?.ok_or_else(|| StoreError::Io(std::io::ErrorKind::NotFound.into()))?;
  let mut moved = 0;
  connection.file_control(rusqlite::DEFAULT_NAME, FileControl::HasMoved(&mut moved))?;
  if moved != 0 {
    return Err(StoreError::SchemaMismatch);
  }
  Ok(())
}

pub(super) fn open_reader(path: &Path) -> Result<Connection, StoreError> {
  let connection = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
  verify_open_file(&connection, path)?;
  Ok(connection)
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::fs::symlink;

  #[test]
  fn missing_target_uses_each_links_parent_and_accepts_absolute_targets() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("nested");
    fs::create_dir(&nested).unwrap();
    let alias = dir.path().join("alias.db");
    let intermediate = nested.join("middle");
    symlink(&intermediate, &alias).unwrap();
    symlink("../state.db", &intermediate).unwrap();
    assert_eq!(main_length(&alias).unwrap(), None);
    let wal = dir.path().join("state.db-wal");
    fs::write(&wal, b"wal").unwrap();
    assert!(matches!(main_length(&alias), Err(StoreError::IncompleteWal)));
    assert_eq!(fs::read(&wal).unwrap(), b"wal");
    assert_eq!(fs::read_link(&alias).unwrap(), intermediate);
    assert_eq!(fs::read_link(intermediate).unwrap(), Path::new("../state.db"));
  }

  #[test]
  fn cyclic_database_links_are_an_io_failure() {
    let dir = tempfile::tempdir().unwrap();
    let alias = dir.path().join("alias.db");
    symlink("middle", &alias).unwrap();
    symlink("alias.db", dir.path().join("middle")).unwrap();
    assert!(matches!(main_length(&alias), Err(StoreError::Io(error)) if error.kind() != io::ErrorKind::NotFound));
  }
}

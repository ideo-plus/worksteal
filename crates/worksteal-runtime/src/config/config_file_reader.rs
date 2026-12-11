//! 設定ファイルの有界読込（REV28-009）。起動時と再読込の両方が使う。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::yaml_prescan::MAX_INPUT_BYTES;
use super::{ConfigErrorCode, ConfigViolation, FieldPath};

/// 設定ファイルを `MAX_INPUT_BYTES` までだけ読む。
///
/// まずメタデータの長さで拒否し、読み込み中に伸びた場合も `take(MAX_INPUT_BYTES + 1)` で上限を超えた時点で
/// 拒否する（全体をメモリに読み込まない）。開けない・読めない場合は `CFG_SYNTAX` の違反にする。
pub fn read_config_bounded(path: &Path) -> Result<Vec<u8>, ConfigViolation> {
  let file = File::open(path).map_err(|error| io_violation(path, &error))?;
  let declared = file.metadata().map_err(|error| io_violation(path, &error))?.len();
  read_bounded(file, declared).map_err(|failure| match failure {
    | BoundedFailure::Io(error) => io_violation(path, &error),
    | BoundedFailure::TooLarge(len) => too_large(len),
  })
}

pub(crate) enum BoundedFailure {
  Io(std::io::Error),
  TooLarge(u64),
}

/// `declared`（メタデータの長さ）で事前に拒否し、`reader` は上限 + 1 バイトまでしか読まない。
pub(crate) fn read_bounded(reader: impl Read, declared: u64) -> Result<Vec<u8>, BoundedFailure> {
  let limit = MAX_INPUT_BYTES as u64;
  if declared > limit {
    return Err(BoundedFailure::TooLarge(declared));
  }
  let mut bytes = Vec::with_capacity(usize::try_from(declared).unwrap_or(MAX_INPUT_BYTES));
  reader.take(limit + 1).read_to_end(&mut bytes).map_err(BoundedFailure::Io)?;
  if bytes.len() > MAX_INPUT_BYTES {
    return Err(BoundedFailure::TooLarge(bytes.len() as u64));
  }
  Ok(bytes)
}

fn too_large(len: u64) -> ConfigViolation {
  let message = format!("input is at least {len} bytes; the limit is {MAX_INPUT_BYTES} bytes");
  ConfigViolation::new(ConfigErrorCode::TooLarge, FieldPath::root(), message)
}

fn io_violation(path: &Path, error: &std::io::Error) -> ConfigViolation {
  let message = format!("cannot read `{}`: {}", path.display(), error.kind());
  ConfigViolation::new(ConfigErrorCode::Syntax, FieldPath::root(), message)
}

#[cfg(test)]
mod tests {
  use std::io::{Cursor, Read};

  use super::{BoundedFailure, MAX_INPUT_BYTES, read_bounded};

  /// 何バイト読まれたかを数える読み手。
  struct Counting<R> {
    inner: R,
    consumed: usize,
  }

  impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
      let n = self.inner.read(buf)?;
      self.consumed += n;
      Ok(n)
    }
  }

  #[test]
  fn a_file_that_grows_while_reading_is_rejected_without_reading_it_all() {
    let grown = vec![b'a'; MAX_INPUT_BYTES * 3];
    let mut counting = Counting { inner: Cursor::new(grown), consumed: 0 };
    let result = read_bounded(&mut counting, 10);
    assert!(matches!(result, Err(BoundedFailure::TooLarge(len)) if len == MAX_INPUT_BYTES as u64 + 1));
    assert_eq!(counting.consumed, MAX_INPUT_BYTES + 1);
  }

  #[test]
  fn declared_length_over_the_limit_is_rejected_before_reading() {
    let mut counting = Counting { inner: Cursor::new(vec![b'a'; 4]), consumed: 0 };
    assert!(matches!(read_bounded(&mut counting, MAX_INPUT_BYTES as u64 + 1), Err(BoundedFailure::TooLarge(_))));
    assert_eq!(counting.consumed, 0);
  }

  #[test]
  fn exactly_the_limit_is_accepted() {
    let bytes = read_bounded(Cursor::new(vec![b'a'; MAX_INPUT_BYTES]), MAX_INPUT_BYTES as u64);
    assert!(matches!(bytes, Ok(b) if b.len() == MAX_INPUT_BYTES));
  }
}

//! `lsof -nP -d cwd -F pn` の出力から、作業ツリー配下を cwd に持つプロセスを探す。

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use super::super::exited_output::plain_spec;
use crate::{AbsoluteProgram, EnvVarName, ExitedOutput, PortError, PortErrorKind};

const LABEL: &str = "lsof";
const STDOUT_LIMIT: usize = 16 << 20;

/// `lsof -F` の出力を解析し、`root`（成分単位の前方一致、`root` 自身を含む）の配下を cwd に持つプロセスがあるかを返す。
/// 行は `p<pid>`・`f<fd>`・`n<path>` だけを受け付け、`p` より前の `f`・`n`、数字でない pid、未知の先頭文字は `Malformed`。
/// `root` は呼び出し側で正規化しておく（macOS の `lsof` は `/private/var/…` のような解決済みのパスを出す）。
pub fn parse_lsof_cwd(stdout: &[u8], root: &Path) -> Result<bool, PortError> {
  if !root.is_absolute() {
    return Err(malformed("root must be absolute"));
  }
  let mut seen_pid = false;
  let mut found = false;
  for line in stdout.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
    let (tag, value) = line.split_at(1);
    match tag {
      | b"p" if !value.is_empty() && value.iter().all(u8::is_ascii_digit) => seen_pid = true,
      | b"f" if seen_pid => {},
      | b"n" if seen_pid => found |= Path::new(OsStr::from_bytes(value)).starts_with(root),
      | _ => return Err(malformed("unexpected line")),
    }
  }
  Ok(found)
}

/// `lsof` を 1 回実行し、`root` の配下を cwd に持つプロセスがあるかを返す。
/// 終了コード 1 は一部のプロセスを読めなかったことを示すので、見つかったときだけ `true` を返し、
/// 見つからなかったときは判別不能として `Unavailable` にする（安全側の向きは呼び出し側が決める）。
pub(crate) fn probe_worktree_processes(
  lsof: &AbsoluteProgram,
  env: &[(EnvVarName, String)],
  root: &Path,
  timeout: Duration,
) -> Result<bool, PortError> {
  let args: Vec<OsString> = ["-nP", "-d", "cwd", "-F", "pn"].into_iter().map(OsString::from).collect();
  let mut spec = plain_spec(lsof, args, env, timeout, None);
  spec.stdout_limit = STDOUT_LIMIT;
  spec.stderr_limit = 64 * 1024;
  let output = ExitedOutput::from_outcome(crate::BoundedProcessRunner::run(&spec), LABEL)?;
  if output.truncated {
    return Err(malformed("output exceeded the limit"));
  }
  let found = parse_lsof_cwd(&output.stdout, root)?;
  match output.code {
    | 0 => Ok(found),
    | 1 if found => Ok(true),
    | code => Err(PortError::new(PortErrorKind::Unavailable, &format!("{LABEL}: incomplete scan (exit code {code})"))),
  }
}

fn malformed(why: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("{LABEL}: {why}"))
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use proptest::prelude::*;

  use super::parse_lsof_cwd;

  #[test]
  fn matches_whole_components_only() {
    let out = b"p10\nfcwd\nn/a/b-extra\np11\nfcwd\nn/x/y\n";
    assert!(!parse_lsof_cwd(out, Path::new("/a/b")).expect("parse"));
    assert!(parse_lsof_cwd(b"p10\nfcwd\nn/a/b/c\n", Path::new("/a/b")).expect("parse"));
    assert!(parse_lsof_cwd(b"p10\nfcwd\nn/a/b\n", Path::new("/a/b")).expect("parse"));
    assert!(parse_lsof_cwd(b"p10\nn/a/b/c\n", Path::new("/a/b")).expect("parse without f lines"));
    assert!(!parse_lsof_cwd(b"", Path::new("/a/b")).expect("empty"));
  }

  #[test]
  fn rejects_lines_outside_the_field_grammar() {
    for bad in [&b"n/a/b\n"[..], b"fcwd\n", b"pabc\n", b"p\n", b"p1\nx/a\n", b"p1\n /a/b\n"] {
      assert!(parse_lsof_cwd(bad, Path::new("/a/b")).is_err(), "{:?}", String::from_utf8_lossy(bad));
    }
    assert!(parse_lsof_cwd(b"p1\nn/a\n", Path::new("relative")).is_err());
  }

  proptest! {
    #[test]
    fn never_panics(out in prop::collection::vec(any::<u8>(), 0..256)) {
      let _ = parse_lsof_cwd(&out, Path::new("/a/b"));
    }
  }
}

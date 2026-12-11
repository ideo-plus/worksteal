//! `lsof -nP -d cwd -F pn` の出力から、作業ツリー配下を cwd に持つプロセスを探す。

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use super::super::exited_output::plain_spec;
use crate::{AbsoluteProgram, EnvVarName, ExitedOutput, PortError, PortErrorKind};

const LABEL: &str = "lsof";
const STDOUT_LIMIT: usize = 16 << 20;

/// `lsof -F` の出力を解析し、各 `root`（成分単位の前方一致、`root` 自身を含む）の配下を cwd に持つプロセスがあるかを返す。
/// 行は `p<pid>`・`f<fd>`・`n<path>` だけを受け付け、`p` より前の `f`・`n`、数字でない pid、未知の先頭文字は `Malformed`。
/// `root` は呼び出し側で正規化しておく（macOS の `lsof` は `/private/var/…` のような解決済みのパスを出す）。
/// `n` の値は `lsof` の表記（`\xHH`・`\b`・`\f`・`\n`・`\r`・`\t`・`^X`）を戻してから比べ、戻せない `\` は `Malformed`。
/// `^` と `\` は名前そのものにも現れうるので、戻す前の字面でも比べる（どちらかが当たれば「ある」）。
/// 複数の `root` を 1 回の走査で調べる（REV31-006：1 ティック 1 回の `lsof` を共有する）。結果は `roots` と同じ順。
pub(crate) fn parse_lsof_cwd_many(stdout: &[u8], roots: &[&Path]) -> Result<Vec<bool>, PortError> {
  if roots.iter().any(|root| !root.is_absolute()) {
    return Err(malformed("root must be absolute"));
  }
  let mut seen_pid = false;
  let mut found = vec![false; roots.len()];
  for line in stdout.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
    let (tag, value) = line.split_at(1);
    match tag {
      | b"p" if !value.is_empty() && value.iter().all(u8::is_ascii_digit) => seen_pid = true,
      | b"f" if seen_pid => {},
      | b"n" if seen_pid => {
        for (hit, root) in found.iter_mut().zip(roots) {
          *hit |= names_path_under(value, root)?;
        }
      },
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
  let found = probe_worktree_processes_many(lsof, env, &[root], timeout)?;
  match found.first() {
    | Some(Ok(hit)) => Ok(*hit),
    | Some(Err(error)) => Err(error.clone()),
    | None => Err(malformed("no result")),
  }
}

/// `lsof` を 1 回だけ実行し、`roots` のそれぞれについて配下を cwd に持つプロセスがあるかを返す（同じ順）。
/// 実行・解析の失敗は全体の `Err`。終了コード 1 では、見つかった `root` だけ `Ok(true)`、ほかは `Unavailable`。
pub(crate) fn probe_worktree_processes_many(
  lsof: &AbsoluteProgram,
  env: &[(EnvVarName, String)],
  roots: &[&Path],
  timeout: Duration,
) -> Result<Vec<Result<bool, PortError>>, PortError> {
  let args: Vec<OsString> = ["-nP", "-d", "cwd", "-F", "pn"].into_iter().map(OsString::from).collect();
  let mut spec = plain_spec(lsof, args, env, timeout, None);
  spec.stdout_limit = STDOUT_LIMIT;
  spec.stderr_limit = 64 * 1024;
  let output = ExitedOutput::from_outcome(crate::BoundedProcessRunner::run(&spec), LABEL)?;
  if output.truncated {
    return Err(malformed("output exceeded the limit"));
  }
  let found = parse_lsof_cwd_many(&output.stdout, roots)?;
  let code = output.code;
  let per_root = |hit: bool| match code {
    | 0 => Ok(hit),
    | 1 if hit => Ok(true),
    | code => Err(PortError::new(PortErrorKind::Unavailable, &format!("{LABEL}: incomplete scan (exit code {code})"))),
  };
  Ok(found.into_iter().map(per_root).collect())
}

fn names_path_under(value: &[u8], root: &Path) -> Result<bool, PortError> {
  let decoded = decode_lsof_name(value)?;
  Ok(Path::new(OsStr::from_bytes(value)).starts_with(root) || Path::new(OsStr::from_bytes(&decoded)).starts_with(root))
}

fn decode_lsof_name(value: &[u8]) -> Result<Vec<u8>, PortError> {
  let mut out = Vec::with_capacity(value.len());
  let mut rest = value;
  while let Some((&byte, tail)) = rest.split_first() {
    let (decoded, consumed) = match byte {
      | b'\\' => decode_backslash(tail)?,
      | b'^' => decode_caret(tail),
      | other => (other, 0),
    };
    out.push(decoded);
    rest = tail.get(consumed..).unwrap_or_default();
  }
  Ok(out)
}

fn decode_backslash(tail: &[u8]) -> Result<(u8, usize), PortError> {
  match tail {
    | [b'x', hi, lo, ..] => hex_digit(*hi)
      .zip(hex_digit(*lo))
      .map(|(hi, lo)| ((hi << 4) | lo, 3))
      .ok_or_else(|| malformed("bad \\x escape in a file name")),
    | [b'b', ..] => Ok((0x08, 1)),
    | [b'f', ..] => Ok((0x0c, 1)),
    | [b'n', ..] => Ok((b'\n', 1)),
    | [b'r', ..] => Ok((b'\r', 1)),
    | [b't', ..] => Ok((b'\t', 1)),
    | [b'\\', ..] => Ok((b'\\', 1)),
    | _ => Err(malformed("undecodable escape in a file name")),
  }
}

/// `^@`〜`^_` は制御文字 0x00〜0x1f、`^?` は 0x7f。それ以外の `^` は字面のまま。
fn decode_caret(tail: &[u8]) -> (u8, usize) {
  match tail.first() {
    | Some(&c @ b'@'..=b'_') => (c - b'@', 1),
    | Some(b'?') => (0x7f, 1),
    | _ => (b'^', 0),
  }
}

fn hex_digit(b: u8) -> Option<u8> {
  char::from(b).to_digit(16).and_then(|d| u8::try_from(d).ok())
}

fn malformed(why: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("{LABEL}: {why}"))
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use proptest::prelude::*;

  use super::parse_lsof_cwd_many;

  fn parse_lsof_cwd(stdout: &[u8], root: &Path) -> Result<bool, crate::PortError> {
    Ok(parse_lsof_cwd_many(stdout, &[root])?.first().copied().unwrap_or(false))
  }

  #[test]
  fn one_scan_answers_every_root_in_order() {
    let out = b"p10\nfcwd\nn/a/b/c\np11\nfcwd\nn/x/y\n";
    let roots = [Path::new("/x/y"), Path::new("/a/b"), Path::new("/q")];
    assert_eq!(parse_lsof_cwd_many(out, &roots).expect("parse"), vec![true, true, false]);
  }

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
  fn decodes_lsof_escapes_before_comparing() {
    let root = Path::new("/tmp/caf\u{e9}");
    assert!(parse_lsof_cwd(b"p1\nn/tmp/caf\\xc3\\xa9/sub\n", root).expect("hex escape"));
    assert!(parse_lsof_cwd(b"p1\nn/tmp/a\\tb\n", Path::new("/tmp/a\tb")).expect("tab escape"));
    assert!(parse_lsof_cwd(b"p1\nn/tmp/a^Ab\n", Path::new("/tmp/a\u{1}b")).expect("caret escape"));
    assert!(parse_lsof_cwd(b"p1\nn/tmp/a^b\n", Path::new("/tmp/a^b")).expect("literal caret"));
    assert!(!parse_lsof_cwd(b"p1\nn/tmp/cafe\n", root).expect("ascii stays as is"));
    for bad in [&b"p1\nn/tmp/\\q\n"[..], b"p1\nn/tmp/\\x4\n", b"p1\nn/tmp/\\xzz\n", b"p1\nn/tmp/\\\n"] {
      assert!(parse_lsof_cwd(bad, root).is_err(), "{:?}", String::from_utf8_lossy(bad));
    }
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

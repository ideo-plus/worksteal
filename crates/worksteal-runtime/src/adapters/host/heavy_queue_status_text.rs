//! `heavy-queue status` の文の解析（札が読めないときの第二案）。

use crate::{PortError, PortErrorKind};

const HEADER: &str = "heavy-queue の同時実行の上限";
const RUNNING: &str = "実行中:";

/// 実行中の行（`実行中:` で始まる行）のうち、`[種類 lean]`・`[種類 apalache]` を含むものを数え、`(lean, apalache)` を返す。
/// 1 行目に上限の見出しが無ければ `Malformed`（別の出力を数えない）。
pub fn parse_status_text(text: &str) -> Result<(u16, u16), PortError> {
  let mut lines = text.lines();
  if !lines.next().is_some_and(|first| first.starts_with(HEADER)) {
    return Err(PortError::new(PortErrorKind::Malformed, "heavy-queue status: missing the header line"));
  }
  let running: Vec<&str> = lines.filter(|line| line.starts_with(RUNNING)).collect();
  let count = |kind: &str| {
    let mark = format!("[種類 {kind}]");
    u16::try_from(running.iter().filter(|line| line.contains(&mark)).count()).unwrap_or(u16::MAX)
  };
  Ok((count("lean"), count("apalache")))
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::parse_status_text;

  const SAMPLE: &str = "heavy-queue の同時実行の上限: 4（/q /s）\n判定役: pid 83646\n\
順番待ち 1 番目: pid 28103 /w/a [種類 lean]（14:20:55 から）\n\
実行中: pid 74478 /w/b [種類 lean]（14:59:19 に並び、15:04:46 から実行）\n\
実行中: pid 99444 /w/c [種類 apalache]（15:08:44 に並び、15:09:23 から実行）\n\
実行中: pid 29558 /w/d [優先 pr:#1]（15:12:56 に並び、15:13:00 から実行）\n";

  #[test]
  fn counts_running_lines_by_kind_only() {
    assert_eq!(parse_status_text(SAMPLE).expect("status"), (1, 1));
    assert_eq!(parse_status_text("heavy-queue の同時実行の上限: 3\n").expect("empty"), (0, 0));
  }

  #[test]
  fn rejects_output_without_the_header() {
    for bad in ["", "error: heavy-queue-decider を起動できません", "実行中: pid 1 /w [種類 lean]"] {
      assert!(parse_status_text(bad).is_err(), "{bad:?}");
    }
  }

  proptest! {
    #[test]
    fn never_panics(text in ".{0,200}") {
      let _ = parse_status_text(&text);
    }
  }
}

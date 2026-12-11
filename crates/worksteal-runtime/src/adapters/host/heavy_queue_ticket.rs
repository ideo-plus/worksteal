//! `heavy-queue` の札（`*.ticket` の JSON）の第一案の読み取り。

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{PortError, PortErrorKind};

const TICKET_SUFFIX: &str = ".ticket";
const STARTED_SUFFIX: &str = ".started";

/// `heavy-queue` の札 1 枚。未知の欄（`ages`・`decider`・`confirms` など）は読み飛ばす。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeavyQueueTicket {
  /// `kind`（`lean`・`apalache` など）。文字列でなければ `None`。
  pub kind: Option<String>,
  /// 並べた作業ディレクトリ。文字列でなければ `None`。
  pub worktree: Option<PathBuf>,
  /// 同名の `.started` があり、実行中か。
  pub started: bool,
}

impl HeavyQueueTicket {
  /// 1 枚の札の最大バイト数。
  pub const MAX_TICKET_BYTES: usize = 4 * 1024;
  /// 読む札の最大枚数。
  pub const MAX_TICKETS: usize = 512;

  /// 札の JSON を解析する。トップレベルがオブジェクトでなければ `Malformed`。
  pub fn parse(bytes: &[u8], started: bool) -> Result<Self, PortError> {
    if bytes.len() > Self::MAX_TICKET_BYTES {
      return Err(malformed("ticket exceeds 4 KiB"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| malformed("ticket is not JSON"))?;
    let Value::Object(fields) = value else { return Err(malformed("ticket is not a JSON object")) };
    let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_string);
    Ok(Self { kind: text("kind"), worktree: text("worktree").map(PathBuf::from), started })
  }

  /// 札の置き場を読む。札が 512 枚を超える、1 枚が 4 KiB を超える、読めない・解析できない札があれば失敗する。
  /// 列挙から読み取りまでの間に消えた札（終わった処理）は飛ばす。
  pub fn scan(dir: &Path) -> Result<Vec<Self>, PortError> {
    let entries = fs::read_dir(dir).map_err(|e| unavailable(&format!("queue dir unreadable ({:?})", e.kind())))?;
    let mut names = Vec::new();
    for entry in entries {
      let entry = entry.map_err(|e| unavailable(&format!("queue dir entry ({:?})", e.kind())))?;
      if let Some(name) = entry.file_name().to_str().filter(|n| n.ends_with(TICKET_SUFFIX) && !n.starts_with('.')) {
        names.push(name.to_string());
      }
      if names.len() > Self::MAX_TICKETS {
        return Err(malformed("more than 512 tickets"));
      }
    }
    let mut tickets = Vec::with_capacity(names.len());
    for name in names {
      let path = dir.join(&name);
      let Some(bytes) = read_capped(&path)? else { continue };
      let started = fs::symlink_metadata(dir.join(format!("{name}{STARTED_SUFFIX}"))).is_ok();
      tickets.push(Self::parse(&bytes, started)?);
    }
    Ok(tickets)
  }

  /// 実行中の札の `(lean, apalache)` の数。
  pub fn running_counts(tickets: &[Self]) -> (u16, u16) {
    let count = |kind: &str| {
      let n = tickets.iter().filter(|t| t.started && t.kind.as_deref() == Some(kind)).count();
      u16::try_from(n).unwrap_or(u16::MAX)
    };
    (count("lean"), count("apalache"))
  }
}

fn read_capped(path: &Path) -> Result<Option<Vec<u8>>, PortError> {
  let file = match File::open(path) {
    | Ok(file) => file,
    | Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
    | Err(error) => return Err(unavailable(&format!("ticket unreadable ({:?})", error.kind()))),
  };
  let mut bytes = Vec::new();
  let limit = u64::try_from(HeavyQueueTicket::MAX_TICKET_BYTES).unwrap_or(u64::MAX).saturating_add(1);
  file.take(limit).read_to_end(&mut bytes).map_err(|e| unavailable(&format!("ticket read ({:?})", e.kind())))?;
  Ok(Some(bytes))
}

fn malformed(why: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("heavy-queue ticket: {why}"))
}

fn unavailable(why: &str) -> PortError {
  PortError::new(PortErrorKind::Unavailable, &format!("heavy-queue ticket: {why}"))
}

#[cfg(test)]
mod tests {
  use std::fs;

  use super::HeavyQueueTicket;

  const LEAN: &str = r#"{"pid":1,"worktree":"/w/a","enqueued":1.5,"exclusive":false,"requested":null,"repo":"o/r","priority":null,"ages":true,"decider":true,"confirms":true,"kind":"lean"}"#;

  #[test]
  fn parses_known_fields_and_ignores_unknown_ones() {
    let ticket = HeavyQueueTicket::parse(LEAN.as_bytes(), true).expect("ticket");
    assert_eq!(ticket.kind.as_deref(), Some("lean"));
    assert_eq!(ticket.worktree.as_deref(), Some(std::path::Path::new("/w/a")));
    let no_kind = HeavyQueueTicket::parse(br#"{"pid":1,"kind":3}"#, false).expect("ticket");
    assert_eq!(no_kind.kind, None);
    for bad in [&b"[]"[..], b"not json", b"\"s\""] {
      assert!(HeavyQueueTicket::parse(bad, false).is_err());
    }
  }

  #[test]
  fn counts_only_started_tickets_by_kind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let write = |name: &str, body: &str| fs::write(dir.path().join(name), body).expect("write");
    write("01-1.ticket", LEAN);
    write("01-1.ticket.started", "");
    write("02-2.ticket", LEAN);
    write("03-3.ticket", &LEAN.replace("lean", "apalache"));
    write("03-3.ticket.started", "");
    write("04-4.ticket", r#"{"pid":4}"#);
    write("04-4.ticket.started", "");
    write(".05-5.ticket.tmp", "partial");
    let tickets = HeavyQueueTicket::scan(dir.path()).expect("scan");
    assert_eq!(tickets.len(), 4);
    assert_eq!(HeavyQueueTicket::running_counts(&tickets), (1, 1));
  }

  #[test]
  fn oversized_or_too_many_tickets_fail_the_scan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let padded = format!(r#"{{"kind":"lean","pad":"{}"}}"#, "x".repeat(HeavyQueueTicket::MAX_TICKET_BYTES));
    fs::write(dir.path().join("01-1.ticket"), padded).expect("write");
    assert!(HeavyQueueTicket::scan(dir.path()).is_err());

    let many = tempfile::tempdir().expect("tempdir");
    for i in 0..=HeavyQueueTicket::MAX_TICKETS {
      fs::write(many.path().join(format!("{i:05}-1.ticket")), "{}").expect("write");
    }
    assert!(HeavyQueueTicket::scan(many.path()).is_err());
    assert!(HeavyQueueTicket::scan(&many.path().join("missing")).is_err());
  }

  #[test]
  fn exactly_the_limits_are_accepted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let empty = r#"{"kind":"lean","pad":""}"#;
    let body = empty
      .replace(r#""pad":"""#, &format!(r#""pad":"{}""#, "x".repeat(HeavyQueueTicket::MAX_TICKET_BYTES - empty.len())));
    assert_eq!(body.len(), HeavyQueueTicket::MAX_TICKET_BYTES);
    fs::write(dir.path().join("01-1.ticket"), &body).expect("write");
    for i in 1..HeavyQueueTicket::MAX_TICKETS {
      fs::write(dir.path().join(format!("{i:05}-2.ticket")), "{}").expect("write");
    }
    assert_eq!(HeavyQueueTicket::scan(dir.path()).expect("scan").len(), HeavyQueueTicket::MAX_TICKETS);
  }
}

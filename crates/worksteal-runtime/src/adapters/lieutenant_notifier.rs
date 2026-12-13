//! `LieutenantNotifierPort` の実装（Orca のメール、または構造化 JSON 1 行）。

use core::fmt;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;

use serde_json::{Value, json};
use worksteal_domain::EscalationReason;

use super::orca::{OrcaCaller, OrcaVerb};
use crate::{
  EscalationChannel, EscalationSettings, LieutenantMessage, LieutenantNotice, LieutenantNotifierPort, PortError,
  PortErrorKind, RepoId,
};

/// 担当 Orca Bot への連絡口。
///
/// リポジトリごとの `escalation.channel` で送り先を選ぶ（未登録は `orca-mail`）。
/// - `stdout`：構造化 JSON を 1 行、出力先へ書く。
/// - `orca-mail`：`orca orchestration send --to=bot:<target> --type=escalation --subject=<固定の要約> --body-file=-`
///   で本文を標準入力から渡す。
///
/// どちらも `idempotency_key` を載せ（メールでは本文の 1 行目）、受け手が重複を除けるようにする。本文には識別子・番号・理由の種類・
/// 設定違反のコードと位置だけを書き、差分・Issue の本文・設定違反のメッセージ・失敗の内容（`detail`）・秘密は書かない。
///
/// 引き継げない未 push 差分の通知（SC-018）だけは、`orca-mail` の本文に元の作業ツリーを `worktree_path: <JSON 文字列>` の
/// 1 行で書く（不明なら `null`）。`stdout` の JSON・件名・引数には書かない。開示を持つ通知は生成時の経路でだけ送り、
/// 登録された経路が違う・登録がないときは送らずに失敗する（既定の `orca-mail` へ振り替えない）。
pub struct LieutenantNotifier {
  caller: Option<OrcaCaller>,
  sink: Box<dyn Write>,
  channels: BTreeMap<RepoId, EscalationChannel>,
}

impl LieutenantNotifier {
  /// 連絡口を作る。`caller` が無いと `orca-mail` の配送は `Rejected` になる。
  pub fn new(caller: Option<OrcaCaller>, sink: Box<dyn Write>) -> Self {
    Self { caller, sink, channels: BTreeMap::new() }
  }

  /// リポジトリの送り先を設定する。
  #[must_use]
  pub fn with_channel(mut self, repo: RepoId, channel: EscalationChannel) -> Self {
    self.channels.insert(repo, channel);
    self
  }

  /// 件名（種類ごとの固定文）。
  pub const fn subject(notice: &LieutenantNotice) -> &'static str {
    match notice {
      | LieutenantNotice::Escalated { .. } => "worksteal: タスクをエスカレーションしました",
      | LieutenantNotice::Handover { .. } => "worksteal: タスクを別のワーカーへ引き継ぎました",
      | LieutenantNotice::ReloadFailed { .. } => "worksteal: 設定の再読込に失敗しました",
      | LieutenantNotice::StopUnconfirmed { .. } => "worksteal: 旧担当の停止を確認できず終了監視へ切り替えました",
      | LieutenantNotice::StopRetryPending { .. } => "worksteal: 旧担当の停止に失敗したため停止を再試行しています",
      | LieutenantNotice::LookupHeld { .. } => "worksteal: 照合で担当の有無を確定できず配送を保留しています",
      | LieutenantNotice::DeliveryAbandoned { .. } => "worksteal: 外部への配送をあきらめました",
      | LieutenantNotice::SnapshotUnavailable { .. } => "worksteal: タスクの取り直しを止めました",
    }
  }

  /// 連絡の内容を JSON で表す（`idempotency_key` の欄を必ず含む）。
  pub fn render_json(message: &LieutenantMessage) -> Value {
    let mut fields = serde_json::Map::new();
    fields.insert("idempotency_key".to_string(), json!(message.idempotency_key.as_str()));
    fields.insert("repo".to_string(), json!(message.repo.as_str()));
    fields.insert("target_bot".to_string(), json!(message.target_bot));
    for (key, value) in notice_fields(&message.body) {
      fields.insert(key.to_string(), value);
    }
    Value::Object(fields)
  }

  /// Orca のメールの本文（1 行目が `idempotency_key: <key>`）。
  pub fn render_body(message: &LieutenantMessage) -> String {
    let mut body = format!("idempotency_key: {}\nrepo: {}\n", message.idempotency_key, message.repo);
    for (key, value) in notice_fields(&message.body) {
      let text = match value {
        | Value::String(text) => text,
        | other => other.to_string(),
      };
      body.push_str(&format!("{key}: {text}\n"));
    }
    if let LieutenantNotice::Escalated { reason: EscalationReason::UnpushedDiffUnsafe, worktree, .. } = &message.body {
      let path = worktree.as_ref().map_or(Value::Null, |disclosure| json!(disclosure.path.to_stored()));
      body.push_str(&format!("worktree_path: {path}\n"));
    }
    body
  }

  fn deliver_stdout(&mut self, message: &LieutenantMessage) -> Result<(), PortError> {
    let mut line = json!({"event": "lieutenant_notice", "notice": Self::render_json(message)}).to_string();
    line.push('\n');
    self.sink.write_all(line.as_bytes()).and_then(|()| self.sink.flush()).map_err(|e| {
      PortError::new(PortErrorKind::Unavailable, &format!("lieutenant notice: write failed ({:?})", e.kind()))
    })
  }

  fn deliver_orca(&self, message: &LieutenantMessage) -> Result<(), PortError> {
    let Some(caller) = &self.caller else {
      return Err(PortError::new(PortErrorKind::Rejected, "lieutenant notice: no orca caller for orca-mail"));
    };
    if !EscalationSettings::is_addressable_bot(&message.target_bot) {
      return Err(PortError::new(PortErrorKind::Rejected, "lieutenant notice: invalid target bot name"));
    }
    let args = vec![
      OsString::from(format!("--to=bot:{}", message.target_bot)),
      OsString::from("--type=escalation"),
      OsString::from(format!("--subject={}", Self::subject(&message.body))),
      OsString::from("--body-file=-"),
    ];
    caller.orchestration(OrcaVerb::Send, args, Some(Self::render_body(message).into_bytes())).map(|_| ())
  }
}

impl fmt::Debug for LieutenantNotifier {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("LieutenantNotifier")
      .field("caller", &self.caller)
      .field("channels", &self.channels)
      .finish_non_exhaustive()
  }
}

impl LieutenantNotifierPort for LieutenantNotifier {
  fn deliver(&mut self, message: &LieutenantMessage) -> Result<(), PortError> {
    let registered = self.channels.get(&message.repo).copied();
    let channel = match (message.body.disclosure(), message.channel) {
      | (Some(disclosure), _) if registered != Some(disclosure.channel) => {
        return Err(PortError::new(PortErrorKind::Unavailable, "lieutenant notice: the fixed route is not registered"));
      },
      | (Some(disclosure), _) => disclosure.channel,
      | (None, Some(channel)) => channel,
      | (None, None) if message.reports_failed_interrupt() => {
        return Err(PortError::new(PortErrorKind::Rejected, "interrupt notification route unresolved"));
      },
      | (None, None) => registered.unwrap_or(EscalationChannel::OrcaMail),
    };
    match channel {
      | EscalationChannel::Stdout => self.deliver_stdout(message),
      | EscalationChannel::OrcaMail => self.deliver_orca(message),
    }
  }
}

fn notice_fields(notice: &LieutenantNotice) -> Vec<(&'static str, Value)> {
  match notice {
    | LieutenantNotice::Escalated { task, reason, pr, unclosed_issues, worktree: _ } => vec![
      ("kind", json!("escalated")),
      ("task", json!(task.as_str())),
      ("reason", json!(format!("{reason:?}"))),
      ("pr", pr.map_or(Value::Null, |n| json!(n.get()))),
      ("unclosed_issues", json!(unclosed_issues.iter().map(|n| n.get()).collect::<Vec<_>>())),
    ],
    | LieutenantNotice::Handover { task, old_worker, stale_epoch, new_worker, new_epoch } => vec![
      ("kind", json!("handover")),
      ("task", json!(task.as_str())),
      ("old_worker", json!(old_worker.as_str())),
      ("stale_epoch", json!(stale_epoch.get())),
      ("new_worker", json!(new_worker.as_str())),
      ("new_epoch", json!(new_epoch.get())),
    ],
    | LieutenantNotice::ReloadFailed { attempted_hash, active_hash, violations } => vec![
      ("kind", json!("reload_failed")),
      ("attempted_hash", attempted_hash.as_ref().map_or(Value::Null, |h| json!(h.to_hex()))),
      ("active_hash", json!(active_hash.to_hex())),
      ("violations", json!(violations.iter().map(|v| format!("{} {}", v.code, v.path)).collect::<Vec<_>>())),
    ],
    | LieutenantNotice::StopUnconfirmed { task, dispatch } => vec![
      ("kind", json!("stop_unconfirmed")),
      ("task", json!(task.as_str())),
      ("dispatch", json!(dispatch.as_str())),
      ("remedy", json!("inspect with `orca orchestration worker-show --dispatch <id> --full`")),
    ],
    | LieutenantNotice::StopRetryPending { task, dispatch } => vec![
      ("kind", json!("stop_retry_pending")),
      ("task", json!(task.as_str())),
      ("dispatch", json!(dispatch.as_str())),
      ("remedy", json!("check Orca worker status; worksteal will retry worker-stop")),
    ],
    | LieutenantNotice::LookupHeld { held_key, task, stop, cause } => vec![
      ("kind", json!("lookup_held")),
      ("held_key", json!(held_key.as_str())),
      ("task", task.as_ref().map_or(Value::Null, |t| json!(t.as_str()))),
      ("operation", json!(if *stop { "stop" } else { "launch" })),
      ("cause", json!(cause.name())),
      (
        "remedy",
        json!(
          "verify in Orca with task-list/worker-list; if confirmed never started, run `worksteal confirm-not-started \
           --config <path> --key <idempotency-key>`"
        ),
      ),
    ],
    | LieutenantNotice::DeliveryAbandoned { abandoned_key, task, detail: _ } => vec![
      ("kind", json!("delivery_abandoned")),
      ("abandoned_key", json!(abandoned_key.as_str())),
      ("task", task.as_ref().map_or(Value::Null, |t| json!(t.as_str()))),
    ],
    | LieutenantNotice::SnapshotUnavailable { task, failures, detail: _ } => {
      vec![("kind", json!("snapshot_unavailable")), ("task", json!(task.as_str())), ("failures", json!(failures))]
    },
  }
}

#[cfg(test)]
mod tests {
  use std::cell::RefCell;
  use std::io::{self, Write};
  use std::rc::Rc;

  use worksteal_domain::{EscalationReason, FencingEpoch, IssueNumber, PrNumber};

  use super::LieutenantNotifier;
  use crate::{
    ConfigErrorCode, ConfigHash, ConfigViolation, EscalationChannel, FieldPath, IdempotencyKey, LieutenantMessage,
    LieutenantNotice, LieutenantNotifierPort, PortErrorKind, RepoId, TaskUlid, WorkerId,
  };

  #[derive(Clone, Default)]
  struct SharedSink(Rc<RefCell<Vec<u8>>>);

  impl Write for SharedSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
      self.0.borrow_mut().extend_from_slice(buf);
      Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
      Ok(())
    }
  }

  fn message(body: LieutenantNotice) -> LieutenantMessage {
    LieutenantMessage {
      channel: None,
      idempotency_key: IdempotencyKey::parse("notify:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:UnpushedDiffUnsafe:3")
        .expect("key"),
      repo: RepoId::parse("o/r").expect("repo"),
      target_bot: "worksteal中将".to_string(),
      body,
    }
  }

  fn escalated() -> LieutenantNotice {
    LieutenantNotice::Escalated {
      task: TaskUlid::parse("01ARZ3NDEKTSV4RRFFQ69G5FAV").expect("ulid"),
      reason: EscalationReason::UnpushedDiffUnsafe,
      pr: Some(PrNumber::new(12).expect("pr")),
      unclosed_issues: vec![IssueNumber::new(5).expect("issue")],
      worktree: None,
    }
  }

  #[test]
  fn stdout_channel_writes_one_json_line_carrying_the_key() {
    let sink = SharedSink::default();
    let repo = RepoId::parse("o/r").expect("repo");
    let mut notifier =
      LieutenantNotifier::new(None, Box::new(sink.clone())).with_channel(repo, EscalationChannel::Stdout);
    notifier.deliver(&message(escalated())).expect("delivered");
    let written = String::from_utf8(sink.0.borrow().clone()).expect("utf8");
    assert_eq!(written.matches('\n').count(), 1);
    let value: serde_json::Value = serde_json::from_str(written.trim_end()).expect("json");
    assert_eq!(value["notice"]["idempotency_key"], "notify:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:UnpushedDiffUnsafe:3");
    assert_eq!(value["notice"]["pr"], 12);
    assert_eq!(value["notice"]["reason"], "UnpushedDiffUnsafe");
  }

  #[test]
  fn body_starts_with_the_key_and_omits_violation_messages() {
    let violation =
      ConfigViolation::new(ConfigErrorCode::Syntax, FieldPath::root().key("token"), "ghp_dummy_secret_value");
    let notice = LieutenantNotice::reload_failed(None, ConfigHash::of_entries(&[]), &[violation]);
    let body = LieutenantNotifier::render_body(&message(notice));
    assert!(body.starts_with("idempotency_key: notify:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:UnpushedDiffUnsafe:3\n"));
    assert!(!body.contains("ghp_dummy_secret_value"));
    assert!(body.contains("token"));
    let handover = LieutenantNotice::Handover {
      task: TaskUlid::parse("01ARZ3NDEKTSV4RRFFQ69G5FAV").expect("ulid"),
      old_worker: WorkerId::parse("w-old").expect("worker"),
      stale_epoch: FencingEpoch::new(2).expect("epoch"),
      new_worker: WorkerId::parse("w-new").expect("worker"),
      new_epoch: FencingEpoch::new(3).expect("epoch"),
    };
    let body = LieutenantNotifier::render_body(&message(handover));
    assert!(body.contains("kind: handover\n") && body.contains("new_epoch: 3\n"));
  }

  #[test]
  fn orca_channel_without_caller_is_rejected() {
    let mut notifier = LieutenantNotifier::new(None, Box::new(io::sink()));
    let error = notifier.deliver(&message(escalated())).expect_err("no caller");
    assert_eq!(error.kind(), PortErrorKind::Rejected);
  }
}

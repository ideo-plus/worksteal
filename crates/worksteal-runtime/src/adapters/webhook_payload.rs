//! 署名検証を通った Webhook のヘッダと本文を `WebhookDelivery` へ分類する。

use serde_json::Value;
use worksteal_domain::{EjectionReason, IssueNumber, ObservedGitHubState, PrNumber, TimestampSecs};

use super::github::parse_github_timestamp;
use super::{delivery_id_hash, map_webhook_ejection_reason};
use crate::{RepoId, RequestHead, WebhookDelivery, WebhookEvent};

const DELIVERY_HEADER: &str = "X-GitHub-Delivery";
const EVENT_HEADER: &str = "X-GitHub-Event";
const MAX_HEADER_VALUE: usize = 64;
/// `Reconcile` の Issue を拾うペイロードのキー（`issues`・`sub_issues`・`issue_dependencies`）。
const ISSUE_KEYS: [&str; 5] = ["issue", "parent_issue", "sub_issue", "blocked_issue", "blocking_issue"];

/// ヘッダと JSON 本文を分類する。形式が崩れていれば `None`（呼び出し側は 400 にする）。
///
/// - `X-GitHub-Delivery` はちょうど 1 個、1〜64 文字の `[0-9A-Za-z-]`。
/// - `X-GitHub-Event` はちょうど 1 個、1〜64 文字の `[a-z_]`。本文は JSON のオブジェクト。
/// - `pull_request` の `enqueued`・`dequeued`（脱落と確認済みの `reason` のもの）・`closed`（マージ済み）は
///   `MergeQueue`。`dequeued` の `reason` が欠落・`null`・`merged` 系・未知の値なら `Reconcile` にする。時刻はペイロードの `pull_request.updated_at`（受信時刻ではない）。
/// - そのほかの `pull_request`、`issues`・`sub_issues`・`issue_dependencies`・`merge_group` は `Reconcile`。
/// - `ping` などそれ以外のイベントは `Ignored`（重複排除の記録だけに使う）。
pub fn classify_webhook(head: &RequestHead, body: &[u8], received_at: TimestampSecs) -> Option<WebhookDelivery> {
  let delivery = single_header(head, DELIVERY_HEADER, |b| b.is_ascii_alphanumeric() || b == b'-')?;
  let event_name = single_header(head, EVENT_HEADER, |b| b.is_ascii_lowercase() || b == b'_')?;
  let payload: Value = serde_json::from_slice(body).ok()?;
  if !payload.is_object() {
    return None;
  }
  let event = match event_name {
    | "pull_request" => pull_request_event(&payload)?,
    | "issues" | "sub_issues" | "issue_dependencies" => {
      WebhookEvent::Reconcile { repo: repo_of(&payload)?, pr: None, issues: issue_numbers(&payload) }
    },
    | "merge_group" => WebhookEvent::Reconcile { repo: repo_of(&payload)?, pr: None, issues: Vec::new() },
    | _ => WebhookEvent::Ignored,
  };
  Some(WebhookDelivery { delivery_id_hash: delivery_id_hash(delivery), received_at, event })
}

fn single_header<'a>(head: &'a RequestHead, name: &str, allowed: fn(u8) -> bool) -> Option<&'a str> {
  let value = head.header(name).filter(|_| head.header_count(name) == 1)?;
  let well_formed = (1..=MAX_HEADER_VALUE).contains(&value.len()) && value.bytes().all(allowed);
  well_formed.then_some(value)
}

fn repo_of(payload: &Value) -> Option<RepoId> {
  RepoId::parse(payload.get("repository")?.get("full_name")?.as_str()?).ok()
}

fn issue_numbers(payload: &Value) -> Vec<IssueNumber> {
  let mut numbers: Vec<IssueNumber> = ISSUE_KEYS
    .iter()
    .filter_map(|key| payload.get(*key)?.get("number")?.as_u64())
    .filter_map(|raw| IssueNumber::new(raw).ok())
    .collect();
  numbers.sort_unstable();
  numbers.dedup();
  numbers
}

fn pull_request_event(payload: &Value) -> Option<WebhookEvent> {
  let repo = repo_of(payload)?;
  let pull_request = payload.get("pull_request")?;
  let pr = PrNumber::new(pull_request.get("number")?.as_u64()?).ok()?;
  Some(match queue_transition(payload, pull_request)? {
    | Some(state) => {
      let at = parse_github_timestamp(pull_request.get("updated_at")?.as_str()?)?;
      WebhookEvent::MergeQueue { repo, pr, state, at }
    },
    | None => WebhookEvent::Reconcile { repo, pr: Some(pr), issues: Vec::new() },
  })
}

/// `pull_request` の `action` から Merge Queue の遷移を読む。外側の `None` は形式違反、内側の `None` は遷移でない。
fn queue_transition(payload: &Value, pull_request: &Value) -> Option<Option<ObservedGitHubState>> {
  Some(match payload.get("action")?.as_str()? {
    | "enqueued" => Some(ObservedGitHubState::InMergeQueue),
    | "dequeued" => dequeue_reason(payload)?.map(ObservedGitHubState::Ejected),
    | "closed" if pull_request.get("merged")?.as_bool()? => Some(ObservedGitHubState::Merged),
    | _ => None,
  })
}

/// `dequeued` の `reason`。外側の `None` は形式違反、内側の `None` は脱落と断定できない（`Reconcile` にする）。
fn dequeue_reason(payload: &Value) -> Option<Option<EjectionReason>> {
  match payload.get("reason") {
    | None | Some(Value::Null) => Some(None),
    | Some(Value::String(reason)) => Some(map_webhook_ejection_reason(Some(reason))),
    | Some(_) => None,
  }
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;
  use serde_json::{Value, json};
  use worksteal_domain::{EjectionReason, IssueNumber, ObservedGitHubState, PrNumber, TimestampSecs};

  use super::classify_webhook;
  use crate::{HeadParse, HttpLimits, RepoId, RequestHead, WebhookEvent, delivery_id_hash, parse_head};

  const RECEIVED: TimestampSecs = TimestampSecs::new(42);

  fn head(headers: &[(&str, &str)]) -> RequestHead {
    let mut raw = String::from("POST /webhook HTTP/1.1\r\nContent-Length: 0\r\n");
    for (name, value) in headers {
      raw.push_str(&format!("{name}: {value}\r\n"));
    }
    raw.push_str("\r\n");
    match parse_head(raw.as_bytes(), &HttpLimits::default()) {
      | HeadParse::Complete { head, .. } => head,
      | other => panic!("test head must parse: {other:?}"),
    }
  }

  fn classify(event: &str, payload: &Value) -> Option<WebhookEvent> {
    let head = head(&[("X-GitHub-Delivery", "72d3162e-cc78-11e3-81ab-4c9367dc0958"), ("X-GitHub-Event", event)]);
    classify_webhook(&head, &serde_json::to_vec(payload).expect("json"), RECEIVED).map(|d| d.event)
  }

  fn repo() -> RepoId {
    RepoId::parse("ideo-plus/worksteal").expect("repo")
  }

  fn pr_payload(action: &str, merged: bool, reason: Option<Value>) -> Value {
    let mut payload = json!({
      "action": action,
      "repository": {"full_name": "ideo-plus/worksteal"},
      "pull_request": {"number": 34, "merged": merged, "updated_at": "2026-12-02T00:00:00Z"}
    });
    if let Some(reason) = reason {
      payload["reason"] = reason;
    }
    payload
  }

  fn at() -> TimestampSecs {
    crate::parse_github_timestamp("2026-12-02T00:00:00Z").expect("ts")
  }

  fn pr() -> PrNumber {
    PrNumber::new(34).expect("pr")
  }

  fn queue(state: ObservedGitHubState) -> WebhookEvent {
    WebhookEvent::MergeQueue { repo: repo(), pr: pr(), state, at: at() }
  }

  fn reconcile_pr() -> WebhookEvent {
    WebhookEvent::Reconcile { repo: repo(), pr: Some(pr()), issues: Vec::new() }
  }

  #[test]
  fn merge_queue_transitions() {
    assert_eq!(
      classify("pull_request", &pr_payload("enqueued", false, None)),
      Some(queue(ObservedGitHubState::InMergeQueue))
    );
    assert_eq!(classify("pull_request", &pr_payload("closed", true, None)), Some(queue(ObservedGitHubState::Merged)));
    let failed = pr_payload("dequeued", false, Some(json!("FAILED_CHECKS")));
    assert_eq!(classify("pull_request", &failed), Some(queue(ObservedGitHubState::Ejected(EjectionReason::CiFailed))));
    let invalid = pr_payload("dequeued", false, Some(json!("invalid_merge_commit")));
    assert_eq!(classify("pull_request", &invalid), Some(queue(ObservedGitHubState::Ejected(EjectionReason::Unknown))));
  }

  #[test]
  fn unconfirmed_dequeue_reasons_reconcile_instead_of_ejecting() {
    for reason in [
      None,
      Some(Value::Null),
      Some(json!("MERGE")),
      Some(json!("MERGED_BY_QUEUE")),
      Some(json!("")),
      Some(json!("other")),
    ] {
      let payload = pr_payload("dequeued", false, reason.clone());
      assert_eq!(classify("pull_request", &payload), Some(reconcile_pr()), "{reason:?}");
    }
  }

  #[test]
  fn merged_dequeue_and_other_pull_request_actions_reconcile() {
    assert_eq!(classify("pull_request", &pr_payload("dequeued", false, Some(json!("merged")))), Some(reconcile_pr()));
    assert_eq!(classify("pull_request", &pr_payload("closed", false, None)), Some(reconcile_pr()));
    assert_eq!(classify("pull_request", &pr_payload("synchronize", false, None)), Some(reconcile_pr()));
    assert_eq!(classify("pull_request", &pr_payload("dequeued", false, Some(json!(3)))), None);
  }

  #[test]
  fn issue_family_and_merge_group_reconcile() {
    let issue = |n: u64| IssueNumber::new(n).expect("issue");
    let issues =
      json!({"action": "edited", "repository": {"full_name": "ideo-plus/worksteal"}, "issue": {"number": 30}});
    assert_eq!(
      classify("issues", &issues),
      Some(WebhookEvent::Reconcile { repo: repo(), pr: None, issues: vec![issue(30)] })
    );
    let sub = json!({"repository": {"full_name": "ideo-plus/worksteal"},
                     "parent_issue": {"number": 5}, "sub_issue": {"number": 30}});
    assert_eq!(
      classify("sub_issues", &sub),
      Some(WebhookEvent::Reconcile { repo: repo(), pr: None, issues: vec![issue(5), issue(30)] })
    );
    let deps = json!({"repository": {"full_name": "ideo-plus/worksteal"},
                      "blocked_issue": {"number": 30}, "blocking_issue": {"number": 29}});
    assert_eq!(
      classify("issue_dependencies", &deps),
      Some(WebhookEvent::Reconcile { repo: repo(), pr: None, issues: vec![issue(29), issue(30)] })
    );
    let group = json!({"action": "checks_requested", "repository": {"full_name": "ideo-plus/worksteal"}});
    assert_eq!(
      classify("merge_group", &group),
      Some(WebhookEvent::Reconcile { repo: repo(), pr: None, issues: vec![] })
    );
  }

  #[test]
  fn ping_and_unknown_events_are_ignored_but_still_need_json() {
    assert_eq!(classify("ping", &json!({"zen": "Keep it logically awesome."})), Some(WebhookEvent::Ignored));
    assert_eq!(classify("star", &json!({})), Some(WebhookEvent::Ignored));
    assert_eq!(classify("ping", &json!([1, 2])), None);
  }

  #[test]
  fn delivery_and_event_headers_are_validated() {
    let body = b"{}";
    let ok = head(&[("X-GitHub-Delivery", "abc-123"), ("X-GitHub-Event", "ping")]);
    let delivery = classify_webhook(&ok, body, RECEIVED).expect("valid");
    assert_eq!(delivery.delivery_id_hash, delivery_id_hash("abc-123"));
    assert_eq!(delivery.received_at, RECEIVED);
    let long = "a".repeat(65);
    for headers in [
      vec![("X-GitHub-Event", "ping")],
      vec![("X-GitHub-Delivery", "abc"), ("X-GitHub-Delivery", "abc"), ("X-GitHub-Event", "ping")],
      vec![("X-GitHub-Delivery", "abc_123"), ("X-GitHub-Event", "ping")],
      vec![("X-GitHub-Delivery", long.as_str()), ("X-GitHub-Event", "ping")],
      vec![("X-GitHub-Delivery", "abc")],
      vec![("X-GitHub-Delivery", "abc"), ("X-GitHub-Event", "Ping")],
      vec![("X-GitHub-Delivery", "abc"), ("X-GitHub-Event", "ping"), ("X-GitHub-Event", "ping")],
    ] {
      assert!(classify_webhook(&head(&headers), body, RECEIVED).is_none(), "{headers:?}");
    }
    assert!(classify_webhook(&ok, b"not json", RECEIVED).is_none());
  }

  #[test]
  fn missing_fields_are_rejected_not_defaulted() {
    let mut no_repo = pr_payload("enqueued", false, None);
    no_repo.as_object_mut().expect("object").remove("repository");
    assert_eq!(classify("pull_request", &no_repo), None);
    let mut bad_time = pr_payload("enqueued", false, None);
    bad_time["pull_request"]["updated_at"] = json!("2026-12-02T00:00:00.5Z");
    assert_eq!(classify("pull_request", &bad_time), None);
    let mut zero = pr_payload("synchronize", false, None);
    zero["pull_request"]["number"] = json!(0);
    assert_eq!(classify("pull_request", &zero), None);
  }

  proptest! {
    #[test]
    fn arbitrary_bodies_and_headers_never_panic(
      delivery in "[ -~]{0,70}", event in "[ -~]{0,20}", body in proptest::collection::vec(any::<u8>(), 0..256),
    ) {
      let head = head(&[("X-GitHub-Delivery", delivery.trim()), ("X-GitHub-Event", event.trim())]);
      let _ = classify_webhook(&head, &body, RECEIVED);
    }

    #[test]
    fn pull_request_payloads_with_arbitrary_fields_never_panic(
      action in prop_oneof![Just("enqueued".to_string()), Just("dequeued".to_string()), Just("closed".to_string()), "[a-z]{0,10}"],
      number in any::<i64>(), merged in prop_oneof![Just(json!(true)), Just(json!(false)), Just(Value::Null), Just(json!("x"))],
      reason in prop_oneof![Just(Value::Null), "[ -~]{0,16}".prop_map(Value::String), Just(json!(1))],
      updated in "[ -~]{0,24}",
    ) {
      let payload = json!({"action": action, "reason": reason, "repository": {"full_name": "a/b"},
        "pull_request": {"number": number, "merged": merged, "updated_at": updated}});
      let _ = classify("pull_request", &payload);
    }

    #[test]
    fn dequeued_ejects_only_for_confirmed_reasons(reason in prop_oneof![
      "[ -~]{0,16}",
      prop::sample::select(vec!["failed_checks", "MERGE_CONFLICT", "manual", "ci-failure", "CI TIMEOUT", "timeout",
        "invalid_merge_commit", "merged", "already_merged"]).prop_map(String::from),
    ]) {
      let normalized: String =
        reason.chars().map(|c| if c == '-' || c.is_whitespace() { '_' } else { c.to_ascii_lowercase() }).collect();
      let confirmed = ["failed_checks", "merge_conflict", "manual", "ci_failure", "ci_timeout", "timeout", "invalid_merge_commit"]
        .contains(&normalized.as_str());
      let event = classify("pull_request", &pr_payload("dequeued", false, Some(json!(reason))));
      let ejected = matches!(event, Some(WebhookEvent::MergeQueue { state: ObservedGitHubState::Ejected(_), .. }));
      prop_assert_eq!(ejected, confirmed);
      if !confirmed {
        prop_assert_eq!(event, Some(reconcile_pr()));
      }
    }
  }
}

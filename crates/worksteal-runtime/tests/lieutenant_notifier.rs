//! `LieutenantNotifier` が配送断念・取り直し停止の連絡を、失敗の内容（`detail`）を漏らさずに書くことを確かめる。

use worksteal_runtime::{IdempotencyKey, LieutenantMessage, LieutenantNotice, LieutenantNotifier, RepoId, TaskUlid};

const TASK: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
const ABANDONED: &str = "orca:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:spawn:2";
const SECRET_DETAIL: &str = "token ghp_dummy_secret_value rejected; diff: +let password = 1;";

fn message(body: LieutenantNotice) -> LieutenantMessage {
  LieutenantMessage {
    channel: None,
    idempotency_key: IdempotencyKey::parse("notify:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:abandoned:2").expect("key"),
    repo: RepoId::parse("o/r").expect("repo"),
    target_bot: "worksteal中将".to_string(),
    body,
  }
}

fn task() -> TaskUlid {
  TaskUlid::parse(TASK).expect("ulid")
}

fn assert_no_detail(message: &LieutenantMessage) {
  let body = LieutenantNotifier::render_body(message);
  let json = LieutenantNotifier::render_json(message).to_string();
  for leaked in ["ghp_dummy_secret_value", "password", "detail"] {
    assert!(!body.contains(leaked), "body leaks {leaked:?}: {body}");
    assert!(!json.contains(leaked), "json leaks {leaked:?}: {json}");
  }
}

#[test]
fn delivery_abandoned_names_the_key_and_task_without_the_detail() {
  let notice = LieutenantNotice::DeliveryAbandoned {
    abandoned_key: IdempotencyKey::parse(ABANDONED).expect("key"),
    task: Some(task()),
    detail: SECRET_DETAIL.to_string(),
  };
  let message = message(notice);
  assert_eq!(LieutenantNotifier::subject(&message.body), "worksteal: 外部への配送をあきらめました");
  let body = LieutenantNotifier::render_body(&message);
  assert!(body.starts_with("idempotency_key: notify:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:abandoned:2\nrepo: o/r\n"));
  assert!(body.contains("kind: delivery_abandoned\n"), "{body}");
  assert!(body.contains(&format!("abandoned_key: {ABANDONED}\n")), "{body}");
  assert!(body.contains(&format!("task: {TASK}\n")), "{body}");
  assert_no_detail(&message);
}

#[test]
fn delivery_abandoned_without_a_task_writes_null() {
  let notice = LieutenantNotice::DeliveryAbandoned {
    abandoned_key: IdempotencyKey::parse(ABANDONED).expect("key"),
    task: None,
    detail: SECRET_DETAIL.to_string(),
  };
  let message = message(notice);
  let json = LieutenantNotifier::render_json(&message);
  assert_eq!(json["kind"], "delivery_abandoned");
  assert!(json["task"].is_null());
  assert_no_detail(&message);
}

#[test]
fn snapshot_unavailable_names_the_task_and_failure_count_without_the_detail() {
  let notice = LieutenantNotice::SnapshotUnavailable { task: task(), failures: 5, detail: SECRET_DETAIL.to_string() };
  let message = message(notice);
  assert_eq!(LieutenantNotifier::subject(&message.body), "worksteal: タスクの取り直しを止めました");
  let body = LieutenantNotifier::render_body(&message);
  assert!(body.contains("kind: snapshot_unavailable\n"), "{body}");
  assert!(body.contains(&format!("task: {TASK}\n")), "{body}");
  assert!(body.contains("failures: 5\n"), "{body}");
  let json = LieutenantNotifier::render_json(&message);
  assert_eq!(json["failures"], 5);
  assert_no_detail(&message);
}

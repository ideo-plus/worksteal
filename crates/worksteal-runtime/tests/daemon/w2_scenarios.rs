//! W2（SC-031・SC-032）：`LocalWebhookServer`（実 TCP・HMAC-SHA256 署名）→ ループ → `RuntimeCore` の E2E。

use serde_json::json;
use worksteal_domain::{IssueNumber, PrNumber, PriorityTier};
use worksteal_runtime::{ControlCommand, DaemonExit, RepoId, TaskUlid};

use crate::harness::{
  Daemon, Endpoints, control, metrics_text, post_webhook, run_daemon, shutdown, tasks_in, wait_status,
};

fn repo() -> RepoId {
  RepoId::parse("acme/alpha").expect("repo")
}

fn pr_event(action: &str, updated_at: &str, reason: Option<&str>) -> Vec<u8> {
  let mut body = json!({
    "action": action,
    "repository": {"full_name": "acme/alpha"},
    "pull_request": {"number": 40, "updated_at": updated_at},
  });
  if let Some(reason) = reason {
    body["reason"] = json!(reason);
  }
  serde_json::to_vec(&body).expect("json")
}

/// 割り当て済みのタスクに PR #40 を紐付け、Merge Queue に入った状態にする。
fn queued_task_with_pr(endpoints: &Endpoints) -> TaskUlid {
  let enqueue = ControlCommand::Enqueue {
    repo: repo(),
    issues: vec![IssueNumber::new(5).expect("issue")],
    parent_issue: None,
    priority: PriorityTier::Normal,
  };
  let result = control(endpoints, "enqueue", enqueue).outcome.expect("enqueued");
  let task = TaskUlid::parse(result["task"].as_str().expect("task")).expect("ulid");
  wait_status(endpoints, |status| tasks_in(status, "Assigned") == 1);
  let report = ControlCommand::ReportStatus {
    repo: repo(),
    task: task.clone(),
    epoch: 1,
    pr: PrNumber::new(40).ok(),
    request_action: None,
  };
  control(endpoints, "link", report).outcome.expect("pr linked");
  let enqueued =
    post_webhook(endpoints.webhook, "d-1", "pull_request", &pr_event("enqueued", "2026-12-11T10:00:00Z", None), true);
  assert!(enqueued.starts_with("HTTP/1.1 202 "), "{enqueued}");
  wait_status(endpoints, |status| tasks_in(status, "InMergeQueue") == 1);
  task
}

/// 監視用の `ping`（`Ignored`）を送り、`ignored` の計数が `count` になるまで待つ。Webhook はスレッドの中で順に
/// ループへ渡るので、これより前に送った配送はすべて処理済みになる。
fn barrier(endpoints: &Endpoints, delivery: &str, count: u64) -> String {
  let ping = post_webhook(endpoints.webhook, delivery, "ping", br#"{"zen":"x"}"#, true);
  assert!(ping.starts_with("HTTP/1.1 202 "), "{ping}");
  let line = format!("worksteal_webhook_requests_total{{result=\"ignored\"}} {count}\n");
  for _ in 0..100 {
    let text = metrics_text(endpoints.metrics);
    if text.contains(&line) {
      return text;
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
  }
  panic!("the barrier ping was never processed");
}

/// SC-031：同じ `X-GitHub-Delivery` の再配送は 202 で受けても核で 1 回だけ処理される（重複は計数だけ）。
#[test]
fn sc_031_duplicate_delivery_is_applied_once_end_to_end() {
  let daemon = Daemon::new();
  let outcome = run_daemon(&daemon, |endpoints| {
    queued_task_with_pr(&endpoints);
    let again =
      post_webhook(endpoints.webhook, "d-1", "pull_request", &pr_event("enqueued", "2026-12-11T10:00:00Z", None), true);
    assert!(again.starts_with("HTTP/1.1 202 "), "a redelivery is still acknowledged: {again}");
    let forged = post_webhook(endpoints.webhook, "d-9", "ping", b"{}", false);
    assert!(forged.starts_with("HTTP/1.1 401 "), "{forged}");
    let text = barrier(&endpoints, "d-2", 1);
    let status = wait_status(&endpoints, |_| true);
    shutdown(&endpoints);
    (text, status)
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  let (text, status) = outcome.client;
  assert!(text.contains("worksteal_webhook_requests_total{result=\"duplicate\"} 1\n"), "{text}");
  assert!(text.contains("worksteal_webhook_requests_total{result=\"accepted\"} 1\n"), "REV46-010: exclusive: {text}");
  assert!(text.contains("worksteal_webhook_requests_total{result=\"ignored\"} 1\n"), "{text}");
  assert!(text.contains("worksteal_webhook_requests_total{result=\"bad_signature\"} 1\n"), "{text}");
  assert_eq!(tasks_in(&status, "InMergeQueue"), 1, "the duplicate did not move the task again");
}

/// SC-031（順序逆転）：先に届いた新しい出来事より古い時刻の出来事は無視され、より新しい出来事だけが効く
/// （SC-032 のポーリングでの回復は Quint の `sc031And032…` が覆う）。
#[test]
fn sc_031_out_of_order_webhook_is_ignored_end_to_end() {
  let daemon = Daemon::new();
  let outcome = run_daemon(&daemon, |endpoints| {
    queued_task_with_pr(&endpoints);
    let stale = pr_event("dequeued", "2026-12-11T09:00:00Z", Some("merge_conflict"));
    assert!(post_webhook(endpoints.webhook, "d-2", "pull_request", &stale, true).starts_with("HTTP/1.1 202 "));
    barrier(&endpoints, "d-3", 1);
    let after_stale = wait_status(&endpoints, |_| true);
    let newer = pr_event("dequeued", "2026-12-11T11:00:00Z", Some("merge_conflict"));
    assert!(post_webhook(endpoints.webhook, "d-4", "pull_request", &newer, true).starts_with("HTTP/1.1 202 "));
    barrier(&endpoints, "d-5", 2);
    let after_newer = wait_status(&endpoints, |_| true);
    shutdown(&endpoints);
    (after_stale, after_newer)
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  let (after_stale, after_newer) = outcome.client;
  assert_eq!(tasks_in(&after_stale, "InMergeQueue"), 1, "the older ejection is ignored: {after_stale}");
  assert_eq!(tasks_in(&after_newer, "InMergeQueue"), 0, "a newer ejection still applies: {after_newer}");
}

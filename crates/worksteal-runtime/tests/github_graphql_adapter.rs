//! `GitHubGraphQlAdapter` を台本どおりに答える偽の `gh` で動かす。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use worksteal_domain::{DurationSecs, EjectionReason, IssueNumber, ObservedGitHubState, PrNumber, TimestampSecs};
use worksteal_runtime::{
  AbsoluteProgram, ClockPort, FakeClock, GitHubGraphQlAdapter, GitHubPort, LabelPolicy, PortErrorKind, RepoId,
  SecretValue, TaskSnapshotRequest,
};

const NOW: TimestampSecs = TimestampSecs::new(1_797_000_000);
const RESET: &str = "2026-12-11T23:51:53Z";
const TOKEN: &str = "test-only-token-value";
const RATE_LIMITED_PAUSE: DurationSecs = DurationSecs::new(60);
/// 照会したリポジトリの GraphQL `id`。
const HOME: &str = "R_kgDOWNkIuc";

/// 呼び出しごとに `resp.<n>`・`code.<n>`・`stderr.<n>` を返し、引数（NUL 区切り）と環境を `args.<n>`・`env.<n>` に残す。
const FAKE_GH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
n=$(cat "$dir/count" 2>/dev/null || echo 0)
n=$((n + 1))
echo "$n" > "$dir/count"
printf '%s\0' "$@" > "$dir/args.$n"
env > "$dir/env.$n"
[ -f "$dir/stderr.$n" ] && cat "$dir/stderr.$n" >&2
[ -f "$dir/resp.$n" ] && cat "$dir/resp.$n"
exit "$(cat "$dir/code.$n" 2>/dev/null || echo 0)"
"#;

struct Script {
  dir: TempDir,
  responses: usize,
}

impl Script {
  fn new() -> Self {
    let dir = tempfile::tempdir().expect("tempdir");
    let gh = dir.path().join("gh");
    fs::write(&gh, FAKE_GH).expect("write gh");
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).expect("chmod");
    Self { dir, responses: 0 }
  }

  fn respond(&mut self, body: &Value) -> &mut Self {
    self.responses += 1;
    fs::write(self.file("resp", self.responses), serde_json::to_vec(body).expect("json")).expect("resp");
    self
  }

  fn fail(&mut self, code: i32, stdout: &str, stderr: &str) -> &mut Self {
    self.responses += 1;
    fs::write(self.file("resp", self.responses), stdout).expect("resp");
    fs::write(self.file("stderr", self.responses), stderr).expect("stderr");
    fs::write(self.file("code", self.responses), code.to_string()).expect("code");
    self
  }

  fn file(&self, kind: &str, n: usize) -> PathBuf {
    self.dir.path().join(format!("{kind}.{n}"))
  }

  fn calls(&self) -> usize {
    fs::read_to_string(self.dir.path().join("count")).map_or(0, |n| n.trim().parse().expect("count"))
  }

  fn args(&self, n: usize) -> Vec<String> {
    let raw = fs::read(self.file("args", n)).expect("args");
    raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
  }

  fn env(&self, n: usize) -> Vec<String> {
    fs::read_to_string(self.file("env", n)).expect("env").lines().map(str::to_string).collect()
  }

  /// `repo()` にラベル方針を設定したアダプタ。
  fn adapter(&self, token: Option<&str>) -> GitHubGraphQlAdapter<FakeClock> {
    self.unconfigured_adapter(token).with_label_policy(repo(), LabelPolicy::default())
  }

  fn unconfigured_adapter(&self, token: Option<&str>) -> GitHubGraphQlAdapter<FakeClock> {
    let gh = AbsoluteProgram::new(&self.dir.path().join("gh")).expect("absolute");
    let token = token.map(|t| SecretValue::from_string(t.to_string()).expect("token"));
    let home = Some(self.dir.path().display().to_string());
    GitHubGraphQlAdapter::new(gh, token, home, Duration::from_secs(10), RATE_LIMITED_PAUSE, FakeClock::new(NOW))
  }
}

fn repo() -> RepoId {
  RepoId::parse("ideo-plus/worksteal").expect("repo")
}

fn issue(n: u64) -> IssueNumber {
  IssueNumber::new(n).expect("issue")
}

fn connection(total: usize, nodes: Vec<Value>, next: Option<&str>) -> Value {
  json!({"totalCount": total, "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next}, "nodes": nodes})
}

fn rate(remaining: u64) -> Value {
  json!({"cost": 1, "remaining": remaining, "resetAt": RESET})
}

fn issue_node(number: u64, labels: &[&str], blocked: Value) -> Value {
  let label_nodes: Vec<Value> = labels.iter().map(|l| json!({"name": l})).collect();
  json!({"number": number, "state": "OPEN", "updatedAt": "2026-12-01T00:00:00Z",
         "labels": connection(labels.len(), label_nodes, None), "parent": null, "blockedBy": blocked})
}

fn no_blockers() -> Value {
  connection(0, vec![], None)
}

fn pr_node(number: u64, state: &str, merged: bool, reason: Option<&str>) -> Value {
  let events = reason.map_or_else(
    || json!([]),
    |r| json!([{"__typename": "RemovedFromMergeQueueEvent", "createdAt": "2026-12-03T00:00:00Z", "reason": r}]),
  );
  json!({"number": number, "state": state, "merged": merged, "updatedAt": "2026-12-01T00:00:00Z",
         "mergeQueueEntry": null, "closingIssuesReferences": connection(1, vec![json!({"number": 1, "repository": {"id": HOME}})], None),
         "timelineItems": {"nodes": events}})
}

fn outer(remaining: u64, key: &str, conn: Value) -> Value {
  json!({"data": {"rateLimit": rate(remaining), "repository": {"id": HOME, key: conn}}})
}

fn has_pair(args: &[String], switch: &str, assignment: &str) -> bool {
  args.windows(2).any(|w| w[0] == switch && w[1] == assignment)
}

#[test]
fn repo_snapshot_pages_manually_and_completes_nested_connections() {
  let mut script = Script::new();
  let blocked_first =
    connection(2, vec![json!({"number": 9, "state": "OPEN", "repository": {"id": HOME}})], Some("b1"));
  script
    .respond(&outer(4000, "issues", connection(2, vec![issue_node(1, &["BUG"], blocked_first)], Some("c1"))))
    .respond(&outer(4000, "issues", connection(2, vec![issue_node(2, &["Worksteal:Exclude"], no_blockers())], None)))
    .respond(&outer(4000, "pullRequests", connection(1, vec![pr_node(34, "OPEN", false, Some("failed_checks"))], None)))
    .respond(&json!({"data": {"rateLimit": rate(3990), "repository": {"id": HOME, "issue": {"blockedBy":
      connection(2, vec![json!({"number": 10, "state": "CLOSED"})], None)}}}}));
  let policy = LabelPolicy::new(vec!["bug".into()], vec!["worksteal:exclude".into()]);
  let mut adapter = script.adapter(None).with_label_policy(repo(), policy);
  let snapshot = adapter.fetch_repo_snapshot(&repo()).expect("snapshot");

  assert_eq!(snapshot.fetch_started_at, NOW);
  assert_eq!(snapshot.issues.len(), 2);
  assert!(snapshot.issues[0].is_bug && !snapshot.issues[0].excluded_by_label);
  assert_eq!(snapshot.issues[0].blocked_by, vec![issue(9)], "closed blocker from the second page is dropped");
  assert!(snapshot.issues[1].excluded_by_label);
  assert_eq!(snapshot.pull_requests.len(), 1);
  assert_eq!(snapshot.pull_requests[0].state, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  assert_eq!(script.calls(), 4);

  let first = script.args(1);
  assert_eq!(&first[..2], ["api", "graphql"]);
  assert!(!first.iter().any(|a| a.contains("paginate")));
  assert!(has_pair(&first, "-f", "owner=ideo-plus") && has_pair(&first, "-f", "name=worksteal"));
  assert!(!first.iter().any(|a| a.starts_with("endCursor=")));
  assert!(has_pair(&script.args(2), "-f", "endCursor=c1"));
  let more = script.args(4);
  assert!(has_pair(&more, "-F", "n=1") && has_pair(&more, "-f", "endCursor=b1"));
  assert!(has_pair(&more, "-F", "blockedBy=true") && has_pair(&more, "-F", "labels=false"));
}

#[test]
fn child_environment_is_an_allow_list_and_token_only_when_configured() {
  let mut script = Script::new();
  script.respond(&outer(4000, "issues", connection(0, vec![], None)));
  script.respond(&outer(4000, "pullRequests", connection(0, vec![], None)));
  script.respond(&outer(4000, "issues", connection(0, vec![], None)));
  script.respond(&outer(4000, "pullRequests", connection(0, vec![], None)));
  script.adapter(None).fetch_repo_snapshot(&repo()).expect("gh_cli");
  script.adapter(Some(TOKEN)).fetch_repo_snapshot(&repo()).expect("token_env");

  let names = |n: usize| -> Vec<String> {
    let mut names: Vec<String> =
      script.env(n).iter().filter_map(|l| l.split_once('=').map(|(k, _)| k.to_string())).collect();
    names.retain(|k| k != "PWD" && k != "SHLVL" && k != "_" && k != "OLDPWD");
    names.sort();
    names
  };
  assert_eq!(names(1), ["GH_PROMPT_DISABLED", "HOME", "LANG", "NO_COLOR", "PATH"]);
  assert_eq!(names(3), ["GH_PROMPT_DISABLED", "GH_TOKEN", "HOME", "LANG", "NO_COLOR", "PATH"]);
  assert!(script.env(1).contains(&"GH_PROMPT_DISABLED=1".to_string()));
  assert!(script.env(1).contains(&"NO_COLOR=1".to_string()));
  assert!(script.env(3).contains(&format!("GH_TOKEN={TOKEN}")));
  assert!(!script.args(3).iter().any(|a| a.contains(TOKEN)), "the token never travels as an argument");
}

#[test]
fn total_count_drift_or_null_nodes_discard_the_observation() {
  let mut drift = Script::new();
  drift
    .respond(&outer(4000, "issues", connection(2, vec![issue_node(1, &[], no_blockers())], Some("c1"))))
    .respond(&outer(4000, "issues", connection(3, vec![issue_node(2, &[], no_blockers())], None)));
  let error = drift.adapter(None).fetch_repo_snapshot(&repo()).expect_err("drift");
  assert_eq!(error.kind(), PortErrorKind::Unavailable);
  assert_eq!(error.detail(), "incomplete_pagination:issues");

  let mut nulls = Script::new();
  nulls.respond(&outer(4000, "issues", connection(2, vec![issue_node(1, &[], no_blockers()), Value::Null], None)));
  let error = nulls.adapter(None).fetch_repo_snapshot(&repo()).expect_err("null node");
  assert_eq!(error.detail(), "incomplete_pagination:issues");
}

#[test]
fn errors_in_the_response_are_malformed_even_when_gh_fails() {
  let mut script = Script::new();
  let body = json!({"data": {"repository": {"issue": null}}, "errors": [{"message": "Invalid input"}]});
  script.fail(1, &body.to_string(), "gh: Invalid input\n");
  let error = script.adapter(None).fetch_repo_snapshot(&repo()).expect_err("errors");
  assert_eq!(error.kind(), PortErrorKind::Malformed);
}

#[test]
fn gh_failures_are_classified_without_echoing_stderr() {
  let mut limited = Script::new();
  limited.fail(1, "", "API rate limit exceeded for user\n");
  let error = limited.adapter(None).fetch_repo_snapshot(&repo()).expect_err("rate limited");
  assert_eq!(error.kind(), PortErrorKind::RateLimited);
  assert!(!error.detail().contains("exceeded"));

  let mut broken = Script::new();
  broken.fail(4, "", "secret-looking diagnostic\n");
  let error = broken.adapter(None).fetch_repo_snapshot(&repo()).expect_err("unavailable");
  assert_eq!(error.kind(), PortErrorKind::Unavailable);
  assert_eq!(error.detail(), "gh_exit:4");
}

#[test]
fn a_rate_limited_gh_failure_pauses_the_following_calls() {
  let mut script = Script::new();
  script.fail(1, "", "API rate limit exceeded for user\n");
  script.respond(&outer(4000, "issues", connection(0, vec![], None)));
  let mut adapter = script.adapter(None);
  assert_eq!(adapter.fetch_repo_snapshot(&repo()).expect_err("limited").kind(), PortErrorKind::RateLimited);
  let paused_until = adapter.rate_limit_window().paused_until(NOW).expect("cooling down after a rate-limited gh");
  assert_eq!(paused_until, NOW.saturating_add(RATE_LIMITED_PAUSE));
  let error = adapter.fetch_repo_snapshot(&repo()).expect_err("still paused");
  assert_eq!((error.kind(), error.detail()), (PortErrorKind::RateLimited, "rate_limit_paused"));
  assert_eq!(script.calls(), 1, "no subprocess while cooling down");
  assert_eq!(adapter.rate_limit_window().paused_until(NOW), Some(paused_until), "a paused call does not extend it");
}

/// 偽の `gh` が 1 回でも動いたら `ELAPSED` 秒進んで見える時計（`gh` の実行に時間がかかった状況）。
struct SlowGhClock {
  count: PathBuf,
}

const ELAPSED: u64 = 61;

impl ClockPort for SlowGhClock {
  fn now_secs(&self) -> TimestampSecs {
    if self.count.exists() { NOW.saturating_add(DurationSecs::new(ELAPSED)) } else { NOW }
  }

  fn now_millis(&self) -> u64 {
    self.now_secs().get().saturating_mul(1000)
  }
}

#[test]
fn the_cool_down_starts_when_gh_reports_the_rate_limit() {
  let mut script = Script::new();
  script.fail(1, "", "API rate limit exceeded for user\n");
  script.respond(&outer(4000, "issues", connection(0, vec![], None)));
  let gh = AbsoluteProgram::new(&script.dir.path().join("gh")).expect("absolute");
  let clock = SlowGhClock { count: script.dir.path().join("count") };
  let mut adapter = GitHubGraphQlAdapter::new(gh, None, None, Duration::from_secs(10), RATE_LIMITED_PAUSE, clock)
    .with_label_policy(repo(), LabelPolicy::default());
  assert_eq!(adapter.fetch_repo_snapshot(&repo()).expect_err("limited").kind(), PortErrorKind::RateLimited);
  let detected_at = NOW.saturating_add(DurationSecs::new(ELAPSED));
  assert_eq!(
    adapter.rate_limit_window().paused_until(detected_at),
    Some(detected_at.saturating_add(RATE_LIMITED_PAUSE))
  );
  let error = adapter.fetch_repo_snapshot(&repo()).expect_err("still cooling down");
  assert_eq!(error.detail(), "rate_limit_paused");
  assert_eq!(script.calls(), 1, "the pause is measured from the failure, not from the spawn");
}

#[test]
fn a_repository_without_a_label_policy_fails_closed_before_calling_gh() {
  let mut script = Script::new();
  script.respond(&outer(4000, "issues", connection(0, vec![], None)));
  let mut adapter = script.unconfigured_adapter(None);
  let error = adapter.fetch_repo_snapshot(&repo()).expect_err("no policy");
  assert_eq!((error.kind(), error.detail()), (PortErrorKind::Unavailable, "label_policy_missing"));
  let request = TaskSnapshotRequest { repo: repo(), issues: vec![issue(30)], pr: None };
  let error = adapter.fetch_task_snapshot(&request).expect_err("no policy");
  assert_eq!(error.detail(), "label_policy_missing");
  assert_eq!(script.calls(), 0);
}

#[test]
fn a_nearly_exhausted_rate_limit_pauses_further_calls() {
  let mut script = Script::new();
  script.respond(&outer(99, "issues", connection(0, vec![], None)));
  let mut adapter = script.adapter(None);
  let error = adapter.fetch_repo_snapshot(&repo()).expect_err("paused before the PR page");
  assert_eq!(error.kind(), PortErrorKind::RateLimited);
  assert_eq!(script.calls(), 1, "no subprocess while paused");
  let reset = worksteal_runtime::parse_github_timestamp(RESET).expect("reset");
  assert_eq!(adapter.rate_limit_window().paused_until(NOW), Some(reset));
}

#[test]
fn task_snapshot_uses_integer_variables_and_leaves_out_closed_unmerged_prs() {
  let mut script = Script::new();
  script.respond(
    &json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "pr": pr_node(40, "CLOSED", false, None)}}}),
  );
  script.respond(&json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, 
    "i0": issue_node(30, &[], no_blockers()), "i1": issue_node(31, &[], no_blockers())}}}));
  let mut adapter = script.adapter(None);
  let request =
    TaskSnapshotRequest { repo: repo(), issues: vec![issue(30), issue(31)], pr: Some(PrNumber::new(40).expect("pr")) };
  let snapshot = adapter.fetch_task_snapshot(&request).expect("task");
  assert_eq!(snapshot.issues.len(), 2);
  assert!(snapshot.pull_request.is_none());
  assert_eq!(adapter.drain_closed_unmerged(), vec![(repo(), PrNumber::new(40).expect("pr"))]);
  assert!(adapter.drain_closed_unmerged().is_empty());
  assert!(has_pair(&script.args(1), "-F", "pr=40"));
  let args = script.args(2);
  assert!(has_pair(&args, "-F", "i0=30") && has_pair(&args, "-F", "i1=31"));
  let query = args.iter().find(|a| a.starts_with("query=")).expect("query");
  assert!(!query.contains("30") && !query.contains("ideo-plus"), "external values stay out of the query text");
}

#[test]
fn task_snapshot_splits_more_than_fifty_issues() {
  let mut script = Script::new();
  let mut first = serde_json::Map::new();
  first.insert("id".to_string(), json!(HOME));
  for index in 0..50u64 {
    first.insert(format!("i{index}"), issue_node(index + 1, &[], no_blockers()));
  }
  script.respond(
    &json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "pr": pr_node(70, "MERGED", true, None)}}}),
  );
  script.respond(&json!({"data": {"rateLimit": rate(4000), "repository": first}}));
  script.respond(
    &json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "i0": issue_node(51, &[], no_blockers())}}}),
  );
  let request = TaskSnapshotRequest {
    repo: repo(),
    issues: (1..=51).map(issue).collect(),
    pr: Some(PrNumber::new(70).expect("pr")),
  };
  let snapshot = script.adapter(None).fetch_task_snapshot(&request).expect("task");
  assert_eq!(snapshot.issues.len(), 51);
  assert_eq!(snapshot.pull_request.expect("pr").state, ObservedGitHubState::Merged);
  assert_eq!(script.calls(), 3);
  assert!(has_pair(&script.args(2), "-F", "i49=50") && !script.args(2).iter().any(|a| a.starts_with("pr=")));
  let third = script.args(3);
  assert!(has_pair(&third, "-F", "i0=51") && !third.iter().any(|a| a.starts_with("pr=") || a.starts_with("i1=")));
}

fn task_args_carry(script: &Script, n: usize) -> (bool, bool) {
  let args = script.args(n);
  (args.iter().any(|a| a.starts_with("pr=")), args.iter().any(|a| a.starts_with("i0=")))
}

#[test]
fn the_pull_request_is_fetched_apart_from_the_issues() {
  let mut script = Script::new();
  script.respond(
    &json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "pr": pr_node(40, "MERGED", true, None)}}}),
  );
  let body = json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "i0": null}},
    "errors": [{"type": "NOT_FOUND", "path": ["repository", "i0"], "message": "Could not resolve to an Issue"}]});
  script.fail(1, &body.to_string(), "gh: Could not resolve to an Issue with the number of 999999.\n");
  let pr = PrNumber::new(40).expect("pr");
  let request = TaskSnapshotRequest { repo: repo(), issues: vec![issue(999_999)], pr: Some(pr) };
  let error = script.adapter(None).fetch_task_snapshot(&request).expect_err("missing issue");
  assert_eq!((error.kind(), error.detail()), (PortErrorKind::Malformed, "graphql_not_found:issue"));
  assert_eq!(script.calls(), 2);
  assert_eq!(task_args_carry(&script, 1), (true, false), "the PR query carries no issue");
  assert_eq!(task_args_carry(&script, 2), (false, true), "the issue query carries no PR");
}

#[test]
fn a_pull_request_alone_is_observed_in_one_query() {
  let mut script = Script::new();
  script.respond(
    &json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "pr": pr_node(40, "MERGED", true, None)}}}),
  );
  let request = TaskSnapshotRequest { repo: repo(), issues: vec![], pr: Some(PrNumber::new(40).expect("pr")) };
  let snapshot = script.adapter(None).fetch_task_snapshot(&request).expect("pr only");
  assert!(snapshot.issues.is_empty());
  assert_eq!(snapshot.pull_request.expect("pr").state, ObservedGitHubState::Merged);
  assert_eq!(script.calls(), 1);
  assert_eq!(task_args_carry(&script, 1), (true, false));
  let query = script.args(1).into_iter().find(|a| a.starts_with("query=")).expect("query");
  assert!(!query.contains("issue("), "{query}");
}

#[test]
fn a_missing_issue_is_reported_as_not_found_whether_gh_fails_or_not() {
  let body = json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "i0": issue_node(30, &[], no_blockers()), "i1": null}},
    "errors": [{"type": "NOT_FOUND", "path": ["repository", "i1"], "message": "Could not resolve to an Issue"}]});
  let request = TaskSnapshotRequest { repo: repo(), issues: vec![issue(30), issue(999_999)], pr: None };
  let mut failing = Script::new();
  failing.fail(1, &body.to_string(), "gh: Could not resolve to an Issue with the number of 999999.\n");
  let mut succeeding = Script::new();
  succeeding.respond(&body);
  for script in [failing, succeeding] {
    let error = script.adapter(None).fetch_task_snapshot(&request).expect_err("not found");
    assert_eq!((error.kind(), error.detail()), (PortErrorKind::Malformed, "graphql_not_found:issue"));
  }
}

#[test]
fn other_graphql_errors_stay_generic() {
  let request = TaskSnapshotRequest { repo: repo(), issues: vec![issue(30)], pr: None };
  for errors in [
    json!([{"type": "NOT_FOUND", "path": ["repository", "i0"]}, {"type": "FORBIDDEN", "path": ["repository", "i0"]}]),
    json!([{"type": "NOT_FOUND", "path": ["repository", "pr"]}]),
    json!([{"type": "NOT_FOUND", "path": ["repository", "ix"]}]),
    json!([{"type": "NOT_FOUND", "path": ["repository", "i0", "labels"]}]),
    json!([{"type": "NOT_FOUND"}]),
    json!("NOT_FOUND"),
  ] {
    let mut script = Script::new();
    script.fail(1, &json!({"data": null, "errors": errors}).to_string(), "gh: error\n");
    let error = script.adapter(None).fetch_task_snapshot(&request).expect_err("errors");
    assert_eq!((error.kind(), error.detail()), (PortErrorKind::Malformed, "graphql_errors"), "{errors}");
  }
}

#[test]
fn a_rate_limit_failure_wins_over_its_errors_body() {
  let mut script = Script::new();
  let body = json!({"data": null, "errors": [{"type": "RATE_LIMITED", "message": "API rate limit exceeded"}]});
  script.fail(1, &body.to_string(), "gh: API rate limit exceeded for user ID 1.\n");
  let error = script.adapter(None).fetch_repo_snapshot(&repo()).expect_err("rate limited");
  assert_eq!(error.kind(), PortErrorKind::RateLimited);
}

#[test]
fn the_outer_connection_stops_at_fifty_pages() {
  let mut script = Script::new();
  for page in 0..51 {
    let cursor = format!("c{page}");
    script.respond(&outer(
      4000,
      "issues",
      connection(10_000, vec![issue_node(page + 1, &[], no_blockers())], Some(&cursor)),
    ));
  }
  let error = script.adapter(None).fetch_repo_snapshot(&repo()).expect_err("cap");
  assert_eq!(error.detail(), "incomplete_pagination:issues");
  assert_eq!(script.calls(), 50);
}

#[test]
fn a_nested_connection_stops_at_twenty_pages() {
  let mut script = Script::new();
  let blocker = |n: u64| json!({"number": n, "state": "OPEN", "repository": {"id": HOME}});
  script
    .respond(&outer(
      4000,
      "issues",
      connection(1, vec![issue_node(1, &[], connection(500, vec![blocker(2)], Some("b0")))], None),
    ))
    .respond(&outer(4000, "pullRequests", connection(0, vec![], None)));
  for page in 1..=20u64 {
    let cursor = format!("b{page}");
    script.respond(&json!({"data": {"rateLimit": rate(4000), "repository": {"id": HOME, "issue": {"blockedBy":
      connection(500, vec![blocker(page + 2)], Some(&cursor))}}}}));
  }
  let error = script.adapter(None).fetch_repo_snapshot(&repo()).expect_err("cap");
  assert_eq!(error.detail(), "incomplete_pagination:blockedBy");
  assert_eq!(script.calls(), 2 + 19, "the first page plus 19 continuations make 20 pages");
}

#[test]
fn debug_hides_the_token() {
  let script = Script::new();
  let rendered = format!("{:?}", script.adapter(Some(TOKEN)));
  assert!(!rendered.contains(TOKEN), "{rendered}");
  assert!(rendered.contains("<redacted>"));
}

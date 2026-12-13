//! `gh api graphql` の応答 JSON をポートの DTO へ写す純関数。
//!
//! どの関数も任意の JSON でパニックせず、想定外の形はすべて `Malformed` にする。
//! 応答に `errors` が 1 件でもあれば、`data` に値があっても使わない。`errors` が要求した Issue の別名の
//! `NOT_FOUND` だけなら `graphql_not_found:issue`、ほかは `graphql_errors` にする。
//!
//! 親・未解決の `blockedBy`・`closingIssuesReferences` が照会したリポジトリ（応答の `repository.id`）と別の
//! リポジトリの Issue なら、DTO は番号しか持てないので `Malformed`（`graphql_cross_repository:<接続名>`）にする。
//! 同じ番号のローカル Issue へ読み替えない。

use serde_json::Value;
use worksteal_domain::{IssueNumber, ObservedGitHubState, PrNumber, TimestampSecs};

use super::LabelPolicy;
use super::github_timestamp::parse_github_timestamp;
use crate::adapters::map_ejection_reason;
use crate::{IssueSnapshot, PortError, PortErrorKind, PullRequestSnapshot};

/// 応答の `rateLimit` の観測。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RateSample {
  pub(crate) remaining: u64,
  pub(crate) reset_at: TimestampSecs,
}

/// 1 ページ分の接続。`null` の要素は `items` に入れない（`total_count` との照合で不足として現れる）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Connection<T> {
  pub(crate) total_count: u64,
  pub(crate) items: Vec<T>,
  pub(crate) next_cursor: Option<String>,
}

/// 外側の接続 1 ページと `rateLimit`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page<T> {
  pub(crate) rate: RateSample,
  pub(crate) connection: Connection<T>,
}

/// 入れ子の接続を補完する前の Issue。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawIssue {
  pub(crate) number: IssueNumber,
  pub(crate) closed: bool,
  pub(crate) updated_at: TimestampSecs,
  pub(crate) parent: Option<IssueNumber>,
  pub(crate) labels: Connection<String>,
  /// `OPEN` の依存は番号、`CLOSED` の依存は `None`（どのリポジトリでも依存として残らないが、件数の照合には数える）。
  pub(crate) blocked_by: Connection<Option<IssueNumber>>,
}

/// PR の状態欄。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrState {
  Open,
  Closed,
  Merged,
}

/// timeline の最後の Merge Queue イベント。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QueueEvent {
  Added { at: TimestampSecs },
  Removed { at: TimestampSecs, reason: Option<String> },
}

/// 入れ子の接続を補完する前の PR。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawPullRequest {
  pub(crate) number: PrNumber,
  state: PrState,
  merged: bool,
  in_merge_queue: bool,
  updated_at: TimestampSecs,
  head_ref_name: Option<String>,
  pub(crate) closing: Connection<IssueNumber>,
  last_queue_event: Option<QueueEvent>,
}

/// PR をスナップショットに入れるかどうか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PullRequestOutcome {
  Snapshot(PullRequestSnapshot),
  /// `CLOSED` かつ未マージ。PR 番号と鮮度を明示的な結果として返す（N5）。
  ClosedUnmerged(crate::ClosedPullRequest),
}

/// 1 タスク分の応答。要求した別名が `null` なら `errors` がなくても `Malformed` にする（部分観測を返さない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskPage {
  pub(crate) rate: RateSample,
  pub(crate) issues: Vec<RawIssue>,
  pub(crate) pull_request: Option<RawPullRequest>,
}

/// 入れ子の接続の続きをどこから読むか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoreTarget {
  Labels,
  BlockedBy,
  Closing,
}

impl MoreTarget {
  /// 照合の失敗に出す接続名。
  pub(crate) const fn name(self) -> &'static str {
    match self {
      | Self::Labels => "labels",
      | Self::BlockedBy => "blockedBy",
      | Self::Closing => "closingIssuesReferences",
    }
  }

  const fn path(self) -> [&'static str; 2] {
    match self {
      | Self::Labels => ["issue", "labels"],
      | Self::BlockedBy => ["issue", "blockedBy"],
      | Self::Closing => ["pullRequest", "closingIssuesReferences"],
    }
  }
}

/// 接続の要素を読む関数。2 つめの引数は照会したリポジトリの `id`。
pub(crate) type ItemParser<T> = fn(&Value, &str) -> Result<T, PortError>;

fn malformed(what: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("graphql_malformed:{what}"))
}

fn cross_repository(what: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("graphql_cross_repository:{what}"))
}

fn field<'a>(value: &'a Value, key: &'static str) -> Result<&'a Value, PortError> {
  value.get(key).ok_or_else(|| malformed(key))
}

fn uint(value: &Value, key: &'static str) -> Result<u64, PortError> {
  field(value, key)?.as_u64().ok_or_else(|| malformed(key))
}

fn text<'a>(value: &'a Value, key: &'static str) -> Result<&'a str, PortError> {
  field(value, key)?.as_str().ok_or_else(|| malformed(key))
}

fn flag(value: &Value, key: &'static str) -> Result<bool, PortError> {
  field(value, key)?.as_bool().ok_or_else(|| malformed(key))
}

fn timestamp(value: &Value, key: &'static str) -> Result<TimestampSecs, PortError> {
  parse_github_timestamp(text(value, key)?).ok_or_else(|| malformed(key))
}

fn issue_number(value: &Value) -> Result<IssueNumber, PortError> {
  IssueNumber::new(uint(value, "number")?).map_err(|_| malformed("number"))
}

/// 照会したリポジトリ `home` の Issue の番号。別リポジトリの Issue なら `graphql_cross_repository:<what>`。
fn local_issue_number(value: &Value, home: &str, what: &str) -> Result<IssueNumber, PortError> {
  let number = issue_number(value)?;
  if text(field(value, "repository")?, "id")? != home {
    return Err(cross_repository(what));
  }
  Ok(number)
}

fn open_or_closed(value: &Value) -> Result<bool, PortError> {
  match text(value, "state")? {
    | "OPEN" => Ok(true),
    | "CLOSED" => Ok(false),
    | _ => Err(malformed("state")),
  }
}

/// 応答の外枠を検査し、`data` と `rateLimit` を返す。
fn envelope(bytes: &[u8]) -> Result<(Value, RateSample), PortError> {
  let root: Value = serde_json::from_slice(bytes).map_err(|_| malformed("json"))?;
  if let Some(error) = classify_errors(&root) {
    return Err(error);
  }
  let data = field(&root, "data")?;
  let rate_value = field(data, "rateLimit")?;
  let rate = RateSample { remaining: uint(rate_value, "remaining")?, reset_at: timestamp(rate_value, "resetAt")? };
  Ok((data.clone(), rate))
}

/// `errors` が空でない配列か配列でない値なら、使えない応答として `Malformed` を返す。
///
/// 全件が `type == "NOT_FOUND"` かつ `path == ["repository", "i<数字>"]`（削除・転送された Issue）なら
/// `graphql_not_found:issue`、ほかは `graphql_errors`。
fn classify_errors(root: &Value) -> Option<PortError> {
  let detail = match root.get("errors") {
    | None | Some(Value::Null) => return None,
    | Some(Value::Array(items)) if items.is_empty() => return None,
    | Some(Value::Array(items)) if items.iter().all(is_issue_not_found) => "graphql_not_found:issue",
    | Some(_) => "graphql_errors",
  };
  Some(PortError::new(PortErrorKind::Malformed, detail))
}

fn is_issue_not_found(error: &Value) -> bool {
  let issue_alias = |alias: &str| {
    alias.strip_prefix('i').is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
  };
  let path = error.get("path").and_then(Value::as_array).map(Vec::as_slice);
  error.get("type").and_then(Value::as_str) == Some("NOT_FOUND")
    && matches!(path, Some([Value::String(root), Value::String(alias)]) if root == "repository" && issue_alias(alias))
}

/// 応答の本文に GraphQL の `errors` が載っていれば、その分類（`gh` が非 0 で終わったときに使う）。
pub(crate) fn response_errors(bytes: &[u8]) -> Option<PortError> {
  serde_json::from_slice::<Value>(bytes).ok().as_ref().and_then(classify_errors)
}

fn connection<T>(
  value: &Value,
  name: &'static str,
  home: &str,
  item: ItemParser<T>,
) -> Result<Connection<T>, PortError> {
  if !value.is_object() {
    return Err(malformed(name));
  }
  let total_count = uint(value, "totalCount")?;
  let page_info = field(value, "pageInfo")?;
  let has_next = flag(page_info, "hasNextPage")?;
  let Some(nodes) = field(value, "nodes")?.as_array() else { return Err(malformed(name)) };
  let items =
    nodes.iter().filter(|node| !node.is_null()).map(|node| item(node, home)).collect::<Result<Vec<_>, _>>()?;
  let next_cursor = if has_next {
    Some(page_info.get("endCursor").and_then(Value::as_str).ok_or_else(|| malformed("endCursor"))?.to_string())
  } else {
    None
  };
  Ok(Connection { total_count, items, next_cursor })
}

/// `labels` の要素。
pub(crate) fn label_item(node: &Value, _home: &str) -> Result<String, PortError> {
  text(node, "name").map(str::to_string)
}

/// `blockedBy` の要素。`OPEN` なら照会したリポジトリの番号、`CLOSED` なら `None`。
pub(crate) fn blocker_item(node: &Value, home: &str) -> Result<Option<IssueNumber>, PortError> {
  issue_number(node)?;
  if !open_or_closed(node)? {
    return Ok(None);
  }
  local_issue_number(node, home, "blockedBy").map(Some)
}

/// `closingIssuesReferences` の要素。
pub(crate) fn closing_item(node: &Value, home: &str) -> Result<IssueNumber, PortError> {
  local_issue_number(node, home, "closingIssuesReferences")
}

fn raw_issue(node: &Value, home: &str) -> Result<RawIssue, PortError> {
  let parent = match field(node, "parent")? {
    | Value::Null => None,
    | parent => Some(local_issue_number(parent, home, "parent")?),
  };
  Ok(RawIssue {
    number: issue_number(node)?,
    closed: !open_or_closed(node)?,
    updated_at: timestamp(node, "updatedAt")?,
    parent,
    labels: connection(field(node, "labels")?, "labels", home, label_item)?,
    blocked_by: connection(field(node, "blockedBy")?, "blockedBy", home, blocker_item)?,
  })
}

fn queue_event(node: &Value) -> Result<QueueEvent, PortError> {
  let at = timestamp(node, "createdAt")?;
  match text(node, "__typename")? {
    | "AddedToMergeQueueEvent" => Ok(QueueEvent::Added { at }),
    | "RemovedFromMergeQueueEvent" => {
      let reason = match field(node, "reason")? {
        | Value::Null => None,
        | Value::String(reason) => Some(reason.clone()),
        | _ => return Err(malformed("reason")),
      };
      Ok(QueueEvent::Removed { at, reason })
    },
    | _ => Err(malformed("__typename")),
  }
}

fn last_queue_event(node: &Value) -> Result<Option<QueueEvent>, PortError> {
  let Some(events) = field(field(node, "timelineItems")?, "nodes")?.as_array() else {
    return Err(malformed("timelineItems"));
  };
  events.last().map(queue_event).transpose()
}

/// `state` と `merged`。`MERGED` と `merged == true` が食い違えば `Malformed`。
fn pr_state(node: &Value) -> Result<(PrState, bool), PortError> {
  let state = match text(node, "state")? {
    | "OPEN" => PrState::Open,
    | "CLOSED" => PrState::Closed,
    | "MERGED" => PrState::Merged,
    | _ => return Err(malformed("state")),
  };
  let merged = flag(node, "merged")?;
  if (state == PrState::Merged) != merged {
    return Err(malformed("merged"));
  }
  Ok((state, merged))
}

fn in_merge_queue(node: &Value) -> Result<bool, PortError> {
  match field(node, "mergeQueueEntry")? {
    | Value::Null => Ok(false),
    | Value::Object(_) => Ok(true),
    | _ => Err(malformed("mergeQueueEntry")),
  }
}

fn raw_pull_request(node: &Value, home: &str) -> Result<RawPullRequest, PortError> {
  let (state, merged) = pr_state(node)?;
  Ok(RawPullRequest {
    number: PrNumber::new(uint(node, "number")?).map_err(|_| malformed("number"))?,
    state,
    merged,
    in_merge_queue: in_merge_queue(node)?,
    updated_at: timestamp(node, "updatedAt")?,
    head_ref_name: same_repo_head(node),
    closing: connection(field(node, "closingIssuesReferences")?, "closingIssuesReferences", home, closing_item)?,
    last_queue_event: last_queue_event(node)?,
  })
}

/// REV31-004：同じリポジトリの PR（`isCrossRepository == false` と明示されたもの）の空でない `headRefName` だけを返す。
/// 欠落・`null`・フォークからの PR は `None`（子作業ツリーの起点に使わない安全側）。
fn same_repo_head(node: &Value) -> Option<String> {
  let same_repo = node.get("isCrossRepository").and_then(Value::as_bool) == Some(false);
  let head = node.get("headRefName").and_then(Value::as_str).filter(|name| !name.is_empty())?;
  same_repo.then(|| head.to_string())
}

/// 応答の `repository` と、その `id`（別リポジトリの Issue を見分ける基準）。
fn repository(data: &Value) -> Result<(&Value, &str), PortError> {
  let repo = field(data, "repository")?;
  if !repo.is_object() {
    return Err(malformed("repository"));
  }
  Ok((repo, text(repo, "id")?))
}

/// `Q_ISSUES` の 1 ページ。
pub(crate) fn parse_issues_page(bytes: &[u8]) -> Result<Page<RawIssue>, PortError> {
  let (data, rate) = envelope(bytes)?;
  let (repo, home) = repository(&data)?;
  let connection = connection(field(repo, "issues")?, "issues", home, raw_issue)?;
  Ok(Page { rate, connection })
}

/// `Q_PRS` の 1 ページ。
pub(crate) fn parse_prs_page(bytes: &[u8]) -> Result<Page<RawPullRequest>, PortError> {
  let (data, rate) = envelope(bytes)?;
  let (repo, home) = repository(&data)?;
  let connection = connection(field(repo, "pullRequests")?, "pullRequests", home, raw_pull_request)?;
  Ok(Page { rate, connection })
}

/// `Q_MORE` の 1 ページ。
pub(crate) fn parse_more_page<T>(bytes: &[u8], target: MoreTarget, item: ItemParser<T>) -> Result<Page<T>, PortError> {
  let (data, rate) = envelope(bytes)?;
  let [owner_key, connection_key] = target.path();
  let (repo, home) = repository(&data)?;
  let connection = connection(field(field(repo, owner_key)?, connection_key)?, target.name(), home, item)?;
  Ok(Page { rate, connection })
}

/// `task_query(issue_count, has_pr)` の応答。
pub(crate) fn parse_task_page(bytes: &[u8], issue_count: usize, has_pr: bool) -> Result<TaskPage, PortError> {
  let (data, rate) = envelope(bytes)?;
  let (repo, home) = repository(&data)?;
  let mut issues = Vec::with_capacity(issue_count);
  for index in 0..issue_count {
    match repo.get(format!("i{index}").as_str()) {
      | None => return Err(malformed("issue_alias")),
      | Some(Value::Null) => return Err(malformed("issue_alias_null")),
      | Some(node) => issues.push(raw_issue(node, home)?),
    }
  }
  let pull_request = match (has_pr, repo.get("pr")) {
    | (false, _) => None,
    | (true, None) => return Err(malformed("pr")),
    | (true, Some(Value::Null)) => return Err(malformed("pr_alias_null")),
    | (true, Some(node)) => Some(raw_pull_request(node, home)?),
  };
  Ok(TaskPage { rate, issues, pull_request })
}

/// 入れ子の接続を補完し終えた Issue を DTO にする。`blocked_by` は `OPEN` のものだけを残す。
pub(crate) fn finish_issue(
  raw: &RawIssue,
  labels: &[String],
  blockers: &[Option<IssueNumber>],
  policy: &LabelPolicy,
) -> IssueSnapshot {
  IssueSnapshot {
    number: raw.number,
    closed: raw.closed,
    is_bug: policy.is_bug(labels),
    excluded_by_label: policy.is_excluded(labels),
    parent: raw.parent,
    blocked_by: blockers.iter().flatten().copied().collect(),
    updated_at: raw.updated_at,
  }
}

/// 入れ子の接続を補完し終えた PR を DTO にする。前回の値を使わず、次の順で状態を決める。
///
/// 1. `merged` なら `Merged`。
/// 2. `OPEN` で `mergeQueueEntry` があれば `InMergeQueue`。
/// 3. `OPEN` で最後の Merge Queue イベントが脱落（理由が `merged` 系でない）なら `Ejected`。
/// 4. ほかの `OPEN` は `Open`。
/// 5. `CLOSED` かつ未マージはスナップショットに入れない。
///
/// `updated_at` は `updatedAt` と最後の Merge Queue イベントの時刻の大きいほう。
pub(crate) fn finish_pull_request(raw: &RawPullRequest, closing_issues: Vec<IssueNumber>) -> PullRequestOutcome {
  let event_at = match &raw.last_queue_event {
    | Some(QueueEvent::Added { at } | QueueEvent::Removed { at, .. }) => Some(*at),
    | None => None,
  };
  let updated_at = event_at.map_or(raw.updated_at, |at| at.max(raw.updated_at));
  let state = match (raw.merged, raw.state, raw.in_merge_queue, &raw.last_queue_event) {
    | (true, ..) => ObservedGitHubState::Merged,
    | (false, PrState::Closed | PrState::Merged, ..) => {
      return PullRequestOutcome::ClosedUnmerged(crate::ClosedPullRequest { number: raw.number, updated_at });
    },
    | (false, PrState::Open, true, _) => ObservedGitHubState::InMergeQueue,
    | (false, PrState::Open, false, Some(QueueEvent::Removed { reason, .. })) => {
      map_ejection_reason(reason.as_deref()).map_or(ObservedGitHubState::Open, ObservedGitHubState::Ejected)
    },
    | (false, PrState::Open, false, _) => ObservedGitHubState::Open,
  };
  PullRequestOutcome::Snapshot(PullRequestSnapshot {
    number: raw.number,
    closing_issues,
    state,
    updated_at,
    head_ref_name: raw.head_ref_name.clone(),
  })
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;
  use serde_json::{Value, json};
  use worksteal_domain::{EjectionReason, IssueNumber, ObservedGitHubState, PrNumber};

  use super::{
    LabelPolicy, MoreTarget, PullRequestOutcome, RawPullRequest, finish_issue, finish_pull_request, label_item,
    parse_issues_page, parse_more_page, parse_prs_page, parse_task_page,
  };
  use crate::PortErrorKind;

  const RATE: &str = r#"{"cost":1,"remaining":4000,"resetAt":"2026-12-11T23:51:53Z"}"#;
  const HOME: &str = "R_home";
  const OTHER: &str = "R_other";

  fn in_repo(id: &str) -> Value {
    json!({"id": id})
  }

  fn issue_node(number: u64) -> Value {
    json!({
      "number": number, "state": "OPEN", "updatedAt": "2026-12-01T00:00:00Z",
      "labels": {"totalCount": 2, "pageInfo": {"hasNextPage": false, "endCursor": null},
                 "nodes": [{"name": "BUG"}, {"name": "docs"}]},
      "parent": {"number": 5, "repository": in_repo(HOME)},
      "blockedBy": {"totalCount": 2, "pageInfo": {"hasNextPage": false, "endCursor": null},
                    "nodes": [{"number": 7, "state": "OPEN", "repository": in_repo(HOME)},
                              {"number": 8, "state": "CLOSED", "repository": in_repo(HOME)}]}
    })
  }

  fn pr_node(state: &str, merged: bool, entry: bool, last_event: Value) -> Value {
    json!({
      "number": 34, "state": state, "merged": merged, "updatedAt": "2026-12-01T00:00:00Z",
      "mergeQueueEntry": if entry { json!({"state": "QUEUED"}) } else { Value::Null },
      "closingIssuesReferences": {"totalCount": 1, "pageInfo": {"hasNextPage": false, "endCursor": null},
                                  "nodes": [{"number": 30, "repository": in_repo(HOME)}]},
      "timelineItems": {"nodes": if last_event.is_null() { json!([]) } else { json!([last_event]) }}
    })
  }

  fn removed(reason: Value) -> Value {
    json!({"__typename": "RemovedFromMergeQueueEvent", "createdAt": "2026-12-02T00:00:00Z", "reason": reason})
  }

  fn page(connection_key: &str, nodes: Vec<Value>, total: usize) -> Vec<u8> {
    let rate: Value = serde_json::from_str(RATE).expect("rate");
    let body = json!({"data": {"rateLimit": rate, "repository": {"id": HOME, connection_key: {
      "totalCount": total, "pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": nodes}}}});
    serde_json::to_vec(&body).expect("json")
  }

  fn raw_pr(node: Value) -> RawPullRequest {
    let mut pages = parse_prs_page(&page("pullRequests", vec![node], 1)).expect("pr page").connection.items;
    pages.remove(0)
  }

  fn state_of(node: Value) -> Option<ObservedGitHubState> {
    match finish_pull_request(&raw_pr(node), Vec::new()) {
      | PullRequestOutcome::Snapshot(snapshot) => Some(snapshot.state),
      | PullRequestOutcome::ClosedUnmerged(_) => None,
    }
  }

  fn issue(n: u64) -> IssueNumber {
    IssueNumber::new(n).expect("non-zero")
  }

  fn head_of(extra: Value) -> Option<String> {
    let mut node = pr_node("OPEN", false, false, Value::Null);
    if let (Some(node), Some(extra)) = (node.as_object_mut(), extra.as_object()) {
      node.extend(extra.clone());
    }
    match finish_pull_request(&raw_pr(node), Vec::new()) {
      | PullRequestOutcome::Snapshot(snapshot) => snapshot.head_ref_name,
      | PullRequestOutcome::ClosedUnmerged(_) => None,
    }
  }

  /// REV31-004：同じリポジトリと明示された PR の head だけを使い、フォーク・欠落・空は `None`。
  #[test]
  fn head_ref_name_is_kept_only_for_same_repository_prs() {
    assert_eq!(head_of(json!({"headRefName": "feature-x", "isCrossRepository": false})), Some("feature-x".into()));
    assert_eq!(head_of(json!({"headRefName": "feature-x", "isCrossRepository": true})), None);
    assert_eq!(head_of(json!({"headRefName": "feature-x"})), None);
    assert_eq!(head_of(json!({"headRefName": "", "isCrossRepository": false})), None);
    assert_eq!(head_of(json!({})), None);
  }

  #[test]
  fn issue_page_maps_labels_parent_and_open_blockers() {
    let parsed = parse_issues_page(&page("issues", vec![issue_node(1)], 1)).expect("page");
    assert_eq!(parsed.rate.remaining, 4000);
    let raw = &parsed.connection.items[0];
    let policy = LabelPolicy::new(vec!["bug".into()], vec!["docs".into()]);
    let blockers: Vec<_> = raw.blocked_by.items.clone();
    let snapshot = finish_issue(raw, &raw.labels.items, &blockers, &policy);
    assert!(snapshot.is_bug && snapshot.excluded_by_label && !snapshot.closed);
    assert_eq!(snapshot.parent, Some(issue(5)));
    assert_eq!(snapshot.blocked_by, vec![issue(7)], "closed blockers are dropped");
  }

  #[test]
  fn errors_alongside_data_discard_the_whole_response() {
    let mut body: Value = serde_json::from_slice(&page("issues", vec![issue_node(1)], 1)).expect("json");
    body["errors"] = json!([{"message": "Invalid input"}]);
    let error = parse_issues_page(&serde_json::to_vec(&body).expect("json")).expect_err("errors");
    assert_eq!(error.kind(), PortErrorKind::Malformed);
    body["errors"] = json!([]);
    assert!(parse_issues_page(&serde_json::to_vec(&body).expect("json")).is_ok(), "empty errors array is fine");
    body["errors"] = json!("boom");
    assert!(parse_issues_page(&serde_json::to_vec(&body).expect("json")).is_err());
  }

  #[test]
  fn only_issue_alias_not_found_errors_get_their_own_detail() {
    let detail = |errors: Value| {
      let mut body: Value = serde_json::from_slice(&page("issues", vec![], 0)).expect("json");
      body["errors"] = errors;
      parse_issues_page(&serde_json::to_vec(&body).expect("json")).expect_err("errors").detail().to_string()
    };
    let not_found = |path: Value| json!({"type": "NOT_FOUND", "path": path});
    assert_eq!(
      detail(json!([not_found(json!(["repository", "i0"])), not_found(json!(["repository", "i12"]))])),
      "graphql_not_found:issue"
    );
    for errors in [
      json!([not_found(json!(["repository", "pr"]))]),
      json!([not_found(json!(["repository", "i"]))]),
      json!([not_found(json!(["repository", "i1x"]))]),
      json!([not_found(json!(["data", "i0"]))]),
      json!([not_found(json!(["repository", "i0", "labels"]))]),
      json!([not_found(json!(["repository", "i0"])), {"type": "FORBIDDEN", "path": ["repository", "i1"]}]),
      json!([{"type": "NOT_FOUND"}]),
      json!({"type": "NOT_FOUND", "path": ["repository", "i0"]}),
    ] {
      assert_eq!(detail(errors.clone()), "graphql_errors", "{errors}");
    }
  }

  #[test]
  fn null_nodes_are_dropped_so_the_count_falls_short() {
    let parsed = parse_issues_page(&page("issues", vec![issue_node(1), Value::Null], 2)).expect("page");
    assert_eq!(parsed.connection.total_count, 2);
    assert_eq!(parsed.connection.items.len(), 1);
  }

  #[test]
  fn next_page_requires_a_cursor() {
    let mut body: Value = serde_json::from_slice(&page("issues", vec![], 0)).expect("json");
    body["data"]["repository"]["issues"]["pageInfo"] = json!({"hasNextPage": true, "endCursor": "Y3Vy"});
    let parsed = parse_issues_page(&serde_json::to_vec(&body).expect("json")).expect("page");
    assert_eq!(parsed.connection.next_cursor.as_deref(), Some("Y3Vy"));
    body["data"]["repository"]["issues"]["pageInfo"] = json!({"hasNextPage": true, "endCursor": null});
    assert!(parse_issues_page(&serde_json::to_vec(&body).expect("json")).is_err());
  }

  #[test]
  fn pull_request_state_follows_the_five_step_order() {
    let none = Value::Null;
    let added = json!({"__typename": "AddedToMergeQueueEvent", "createdAt": "2026-12-02T00:00:00Z"});
    assert_eq!(state_of(pr_node("MERGED", true, false, none.clone())), Some(ObservedGitHubState::Merged));
    assert_eq!(state_of(pr_node("OPEN", false, true, added.clone())), Some(ObservedGitHubState::InMergeQueue));
    assert_eq!(
      state_of(pr_node("OPEN", false, true, removed(json!("manual")))),
      Some(ObservedGitHubState::InMergeQueue)
    );
    assert_eq!(state_of(pr_node("OPEN", false, false, added)), Some(ObservedGitHubState::Open));
    assert_eq!(state_of(pr_node("OPEN", false, false, none.clone())), Some(ObservedGitHubState::Open));
    assert_eq!(state_of(pr_node("CLOSED", false, false, none)), None, "closed and unmerged is left out");
  }

  #[test]
  fn every_observed_removal_reason_maps() {
    let cases = [
      (json!("merged"), ObservedGitHubState::Open),
      (json!("failed_checks"), ObservedGitHubState::Ejected(EjectionReason::CiFailed)),
      (json!("merge_conflict"), ObservedGitHubState::Ejected(EjectionReason::MergeConflict)),
      (json!("manual"), ObservedGitHubState::Ejected(EjectionReason::RemovedByUser)),
      (json!("invalid_merge_commit"), ObservedGitHubState::Ejected(EjectionReason::Unknown)),
      (Value::Null, ObservedGitHubState::Ejected(EjectionReason::Unknown)),
    ];
    for (reason, expected) in cases {
      assert_eq!(state_of(pr_node("OPEN", false, false, removed(reason.clone()))), Some(expected), "{reason}");
    }
  }

  #[test]
  fn pull_request_takes_the_later_of_update_and_queue_event() {
    let PullRequestOutcome::Snapshot(snapshot) =
      finish_pull_request(&raw_pr(pr_node("OPEN", false, false, removed(json!("manual")))), vec![issue(30)])
    else {
      panic!("open PR is a snapshot");
    };
    assert_eq!(
      snapshot.updated_at,
      crate::adapters::github::parse_github_timestamp("2026-12-02T00:00:00Z").expect("ts")
    );
    assert_eq!(snapshot.number, PrNumber::new(34).expect("pr"));
    assert_eq!(snapshot.closing_issues, vec![issue(30)]);
  }

  #[test]
  fn merged_flag_and_state_must_agree() {
    let body = page("pullRequests", vec![pr_node("MERGED", false, false, Value::Null)], 1);
    assert_eq!(parse_prs_page(&body).expect_err("inconsistent").kind(), PortErrorKind::Malformed);
  }

  #[test]
  fn blocked_by_cycles_are_kept_as_is() {
    let mut a = issue_node(1);
    let mut b = issue_node(7);
    a["blockedBy"]["nodes"] = json!([{"number": 7, "state": "OPEN", "repository": in_repo(HOME)}]);
    a["blockedBy"]["totalCount"] = json!(1);
    b["blockedBy"]["nodes"] = json!([{"number": 1, "state": "OPEN", "repository": in_repo(HOME)}]);
    b["blockedBy"]["totalCount"] = json!(1);
    let parsed = parse_issues_page(&page("issues", vec![a, b], 2)).expect("page");
    let policy = LabelPolicy::default();
    let snapshots: Vec<_> = parsed
      .connection
      .items
      .iter()
      .map(|raw| finish_issue(raw, &raw.labels.items, &raw.blocked_by.items, &policy))
      .collect();
    assert_eq!(snapshots[0].blocked_by, vec![issue(7)]);
    assert_eq!(snapshots[1].blocked_by, vec![issue(1)]);
  }

  fn task_body(mut repository: Value) -> Vec<u8> {
    let rate: Value = serde_json::from_str(RATE).expect("rate");
    repository["id"] = json!(HOME);
    serde_json::to_vec(&json!({"data": {"rateLimit": rate, "repository": repository}})).expect("json")
  }

  #[test]
  fn task_page_reads_every_requested_alias() {
    let body =
      task_body(json!({"i0": issue_node(1), "i1": issue_node(2), "pr": pr_node("OPEN", false, true, Value::Null)}));
    let parsed = parse_task_page(&body, 2, true).expect("task");
    assert_eq!(parsed.issues.len(), 2);
    assert!(parsed.pull_request.is_some());
    assert!(parse_task_page(&body, 3, true).is_err(), "alias missing");
  }

  #[test]
  fn a_null_alias_fails_closed_instead_of_being_skipped() {
    let null_issue =
      task_body(json!({"i0": issue_node(1), "i1": Value::Null, "pr": pr_node("OPEN", false, true, Value::Null)}));
    let error = parse_task_page(&null_issue, 2, true).expect_err("null issue alias");
    assert_eq!((error.kind(), error.detail()), (PortErrorKind::Malformed, "graphql_malformed:issue_alias_null"));
    let null_pr = task_body(json!({"i0": issue_node(1), "pr": Value::Null}));
    let error = parse_task_page(&null_pr, 1, true).expect_err("null pr alias");
    assert_eq!((error.kind(), error.detail()), (PortErrorKind::Malformed, "graphql_malformed:pr_alias_null"));
  }

  #[test]
  fn more_page_reads_the_selected_connection() {
    let rate: Value = serde_json::from_str(RATE).expect("rate");
    let body = json!({"data": {"rateLimit": rate, "repository": {"id": HOME, "issue": {"labels": {
      "totalCount": 101, "pageInfo": {"hasNextPage": false, "endCursor": "x"}, "nodes": [{"name": "late"}]}}}}});
    let parsed =
      parse_more_page(&serde_json::to_vec(&body).expect("json"), MoreTarget::Labels, label_item).expect("more");
    assert_eq!(parsed.connection.items, vec!["late".to_string()]);
    assert_eq!(parsed.connection.total_count, 101);
  }

  #[test]
  fn a_parent_in_another_repository_is_rejected_not_renumbered() {
    let mut node = issue_node(1);
    node["parent"]["repository"] = in_repo(OTHER);
    let error = parse_issues_page(&page("issues", vec![node.clone()], 1)).expect_err("cross-repository parent");
    assert_eq!((error.kind(), error.detail()), (PortErrorKind::Malformed, "graphql_cross_repository:parent"));
    let error =
      parse_task_page(&task_body(json!({"i0": node})), 1, false).expect_err("cross-repository parent in a task");
    assert_eq!(error.detail(), "graphql_cross_repository:parent");
  }

  #[test]
  fn an_open_blocker_in_another_repository_is_rejected_and_a_closed_one_is_ignored() {
    let mut node = issue_node(1);
    node["blockedBy"]["nodes"][0]["repository"] = in_repo(OTHER);
    let error = parse_issues_page(&page("issues", vec![node], 1)).expect_err("cross-repository open blocker");
    assert_eq!((error.kind(), error.detail()), (PortErrorKind::Malformed, "graphql_cross_repository:blockedBy"));
    let mut node = issue_node(1);
    node["blockedBy"]["nodes"][1]["repository"] = in_repo(OTHER);
    let parsed = parse_issues_page(&page("issues", vec![node], 1)).expect("a closed blocker never blocks");
    let raw = &parsed.connection.items[0];
    let snapshot = finish_issue(raw, &raw.labels.items, &raw.blocked_by.items, &LabelPolicy::default());
    assert_eq!(snapshot.blocked_by, vec![issue(7)]);
    assert_eq!(raw.blocked_by.items.len(), 2, "every node still counts toward totalCount");
  }

  #[test]
  fn a_closing_reference_to_another_repository_is_rejected() {
    let mut node = pr_node("OPEN", false, false, Value::Null);
    node["closingIssuesReferences"]["nodes"][0]["repository"] = in_repo(OTHER);
    let error = parse_prs_page(&page("pullRequests", vec![node], 1)).expect_err("cross-repository closing issue");
    assert_eq!(
      (error.kind(), error.detail()),
      (PortErrorKind::Malformed, "graphql_cross_repository:closingIssuesReferences")
    );
    let rate: Value = serde_json::from_str(RATE).expect("rate");
    let more = json!({"data": {"rateLimit": rate, "repository": {"id": HOME, "pullRequest": {"closingIssuesReferences": {
      "totalCount": 1, "pageInfo": {"hasNextPage": false, "endCursor": null},
      "nodes": [{"number": 7, "repository": in_repo(OTHER)}]}}}}});
    let error = parse_more_page(&serde_json::to_vec(&more).expect("json"), MoreTarget::Closing, super::closing_item)
      .expect_err("cross-repository closing issue on a later page");
    assert_eq!(error.detail(), "graphql_cross_repository:closingIssuesReferences");
  }

  fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
      Just(Value::Null),
      any::<bool>().prop_map(Value::Bool),
      any::<i64>().prop_map(|n| json!(n)),
      any::<u64>().prop_map(|n| json!(n)),
      "[ -~]{0,24}".prop_map(Value::String),
      Just(json!("2026-12-01T00:00:00Z")),
      Just(json!("OPEN")),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
      let keys = prop_oneof![
        Just("data".to_string()),
        Just("errors".to_string()),
        Just("repository".to_string()),
        Just("issues".to_string()),
        Just("nodes".to_string()),
        Just("totalCount".to_string()),
        Just("pageInfo".to_string()),
        Just("rateLimit".to_string()),
        "[a-z]{1,8}".prop_map(String::from),
      ];
      prop_oneof![
        proptest::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
        proptest::collection::btree_map(keys, inner, 0..6).prop_map(|m| Value::Object(m.into_iter().collect())),
      ]
    })
  }

  /// 正しい応答の 1 か所を任意の値に差し替える。
  fn mutate(value: &mut Value, path: &[usize], replacement: Value) {
    let Some((first, rest)) = path.split_first() else {
      *value = replacement;
      return;
    };
    match value {
      | Value::Object(map) if !map.is_empty() => {
        let key = map.keys().nth(first % map.len()).cloned().expect("key");
        mutate(map.get_mut(&key).expect("present"), rest, replacement);
      },
      | Value::Array(items) if !items.is_empty() => {
        let len = items.len();
        mutate(&mut items[first % len], rest, replacement);
      },
      | _ => *value = replacement,
    }
  }

  proptest! {
    #[test]
    fn arbitrary_json_never_panics(value in arbitrary_json(), count in 0usize..4, has_pr in any::<bool>()) {
      let bytes = serde_json::to_vec(&value).expect("json");
      let _ = parse_issues_page(&bytes);
      let _ = parse_prs_page(&bytes);
      let _ = parse_more_page(&bytes, MoreTarget::BlockedBy, super::blocker_item);
      let _ = parse_task_page(&bytes, count, has_pr);
    }

    #[test]
    fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
      prop_assert!(parse_issues_page(&bytes).is_err() || serde_json::from_slice::<Value>(&bytes).is_ok());
    }

    #[test]
    fn mutated_valid_responses_never_panic(
      path in proptest::collection::vec(any::<usize>(), 0..8), replacement in arbitrary_json(),
    ) {
      let mut issues: Value = serde_json::from_slice(&page("issues", vec![issue_node(1), issue_node(2)], 2)).expect("json");
      mutate(&mut issues, &path, replacement.clone());
      let _ = parse_issues_page(&serde_json::to_vec(&issues).expect("json"));
      let pr = pr_node("OPEN", false, false, removed(json!("failed_checks")));
      let mut prs: Value = serde_json::from_slice(&page("pullRequests", vec![pr], 1)).expect("json");
      mutate(&mut prs, &path, replacement);
      if let Ok(parsed) = parse_prs_page(&serde_json::to_vec(&prs).expect("json")) {
        for raw in &parsed.connection.items {
          let _ = finish_pull_request(raw, raw.closing.items.clone());
        }
      }
    }

    #[test]
    fn any_errors_entry_discards_the_response(message in "[ -~]{0,32}") {
      let mut body: Value = serde_json::from_slice(&page("issues", vec![issue_node(1)], 1)).expect("json");
      body["errors"] = json!([{"message": message}]);
      prop_assert!(parse_issues_page(&serde_json::to_vec(&body).expect("json")).is_err());
    }
  }
}

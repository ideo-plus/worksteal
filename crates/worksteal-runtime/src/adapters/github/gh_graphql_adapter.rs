//! `gh api graphql` を有界サブプロセスで呼ぶ `GitHubPort` の実装。

use core::fmt;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::time::Duration;

use worksteal_domain::{DurationSecs, IssueNumber, PrNumber};

use super::graphql_query_text::{Q_ISSUES, Q_MORE, Q_PRS, TASK_QUERY_MAX_ISSUES, task_query};
use super::graphql_snapshot::{
  Connection, ItemParser, MoreTarget, Page, PullRequestOutcome, RawIssue, RawPullRequest, blocker_item, closing_item,
  finish_issue, finish_pull_request, label_item, parse_issues_page, parse_more_page, parse_prs_page, parse_task_page,
  response_errors,
};
use super::{LabelPolicy, PaginationLedger, RateLimitWindow};
use crate::{
  AbsoluteProgram, BoundedProcessRunner, ClockPort, EnvValue, EnvVarName, GitHubPort, IssueSnapshot, PortError,
  PortErrorKind, ProcessOutcome, ProcessSpec, RepoId, RepoSnapshot, SecretValue, TaskSnapshot, TaskSnapshotRequest,
};

const OUTER_MAX_PAGES: usize = 50;
const NESTED_MAX_PAGES: usize = 20;
const STDOUT_LIMIT: usize = 8 << 20;
const STDERR_LIMIT: usize = 64 << 10;
const STDERR_INSPECT: usize = 1024;
const CHILD_PATH: &str = "/usr/bin:/bin";

/// `gh` に渡す 1 つの変数。文字列は `-f`（型変換しない）、整数と真偽値は `-F` で渡す。
enum GhVariable {
  Text(&'static str, String),
  Int(String, u64),
  Bool(&'static str, bool),
}

/// `owner` と `name`。
struct RepoCoords<'a> {
  owner: &'a str,
  name: &'a str,
}

impl<'a> RepoCoords<'a> {
  fn of(repo: &'a RepoId) -> Self {
    let (owner, name) = repo.as_str().split_once('/').unwrap_or((repo.as_str(), ""));
    Self { owner, name }
  }

  fn variables(&self) -> Vec<GhVariable> {
    vec![GhVariable::Text("owner", self.owner.to_string()), GhVariable::Text("name", self.name.to_string())]
  }
}

/// `gh api graphql` を呼ぶ GitHub の観測口。
///
/// - `--paginate` は使わず、1 ページを 1 回のサブプロセスにしてカーソルを自分で回す（外側 50 ページ、
///   入れ子の接続ごとに 20 ページまで）。`totalCount` と件数が合わない観測は全体を捨てる。
/// - 子プロセスの環境は `PATH`・`HOME`・`LANG`・`GH_PROMPT_DISABLED=1`・`NO_COLOR=1` と、トークンを
///   与えたときの `GH_TOKEN` だけにする。
/// - 応答の `rateLimit` を [`RateLimitWindow`] に記録し、残りが少ないときは呼び出さずに `RateLimited` を返す。
///   `gh` 自体がレート制限で失敗したときも、冷却期限を窓に記録して以後の呼び出しを止める。
/// - 窓の期限を判断するため、アダプタは自分の [`ClockPort`] で時刻を読む（核へ渡す時刻はドライバが読む。
///   ここで読んだ時刻は窓と `fetch_started_at` にだけ使う）。
/// - ラベル方針を設定していないリポジトリは、`gh` を呼ばずに `Unavailable`（`label_policy_missing`）にする。
/// - 親・未解決の `blockedBy`・`closingIssuesReferences` に別リポジトリの Issue があれば、番号だけに読み替えず
///   観測全体を `Malformed`（`graphql_cross_repository:<接続名>`）にする。
/// - `fetch_task_snapshot` は PR を Issue と別のクエリで取る。削除・転送された Issue の `NOT_FOUND` は
///   `Malformed`（`graphql_not_found:issue`）になり、`issues` を空にした PR だけの要求はその影響を受けない。
/// - 閉じた未マージの PR は観測に入れず、[`Self::drain_closed_unmerged`] で取り出せるように残す。
pub struct GitHubGraphQlAdapter<C> {
  gh: AbsoluteProgram,
  token: Option<SecretValue>,
  home: Option<String>,
  timeout: Duration,
  rate_limited_pause: DurationSecs,
  clock: C,
  policies: BTreeMap<RepoId, LabelPolicy>,
  rate: RateLimitWindow,
  closed_unmerged: Vec<(RepoId, PrNumber)>,
}

impl<C: ClockPort> GitHubGraphQlAdapter<C> {
  /// `gh` の絶対パス、`token_env` から読んだトークン（`gh_cli` なら `None`）、`gh` の設定を探す `HOME`、
  /// 1 回の呼び出しの期限、`gh` がレート制限で失敗したときに止める最短の秒数、時計から作る。
  pub fn new(
    gh: AbsoluteProgram,
    token: Option<SecretValue>,
    home: Option<String>,
    timeout: Duration,
    rate_limited_pause: DurationSecs,
    clock: C,
  ) -> Self {
    Self {
      gh,
      token,
      home,
      timeout,
      rate_limited_pause,
      clock,
      policies: BTreeMap::new(),
      rate: RateLimitWindow::new(),
      closed_unmerged: Vec::new(),
    }
  }

  /// リポジトリのラベルの解釈を設定する（未設定のリポジトリの観測は `label_policy_missing` で失敗する）。
  #[must_use]
  pub fn with_label_policy(mut self, repo: RepoId, policy: LabelPolicy) -> Self {
    self.policies.insert(repo, policy);
    self
  }

  /// 前のアダプタの `rateLimit` の窓と冷却期限を引き継ぐ（再読込で組み直しても止めている間は止め続ける。RR46-004）。
  #[must_use]
  pub fn with_rate_window(mut self, rate: RateLimitWindow) -> Self {
    self.rate = rate;
    self
  }

  /// これまでの応答から見た `rateLimit` の窓（次の周期の決定に使う）。
  pub const fn rate_limit_window(&self) -> &RateLimitWindow {
    &self.rate
  }

  /// 観測から外した閉じた未マージの PR を取り出す（警告と監査用）。
  pub fn drain_closed_unmerged(&mut self) -> Vec<(RepoId, PrNumber)> {
    core::mem::take(&mut self.closed_unmerged)
  }

  fn policy(&self, repo: &RepoId) -> Result<LabelPolicy, PortError> {
    self.policies.get(repo).cloned().ok_or_else(|| PortError::new(PortErrorKind::Unavailable, "label_policy_missing"))
  }

  fn spec(&self, query: &str, variables: &[GhVariable]) -> ProcessSpec {
    let mut args: Vec<OsString> = vec!["api".into(), "graphql".into(), "-f".into(), format!("query={query}").into()];
    for variable in variables {
      let (switch, assignment) = match variable {
        | GhVariable::Text(name, value) => ("-f", format!("{name}={value}")),
        | GhVariable::Int(name, value) => ("-F", format!("{name}={value}")),
        | GhVariable::Bool(name, value) => ("-F", format!("{name}={value}")),
      };
      args.push(switch.into());
      args.push(assignment.into());
    }
    let mut spec = ProcessSpec::new(self.gh.clone());
    spec.args = args;
    spec.env = self.child_env();
    spec.timeout = self.timeout;
    spec.stdout_limit = STDOUT_LIMIT;
    spec.stderr_limit = STDERR_LIMIT;
    spec
  }

  fn child_env(&self) -> Vec<(EnvVarName, EnvValue)> {
    let mut plain = vec![("PATH", CHILD_PATH.to_string()), ("LANG", "C.UTF-8".to_string())];
    plain.extend([("GH_PROMPT_DISABLED", "1".to_string()), ("NO_COLOR", "1".to_string())]);
    if let Some(home) = &self.home {
      plain.push(("HOME", home.clone()));
    }
    let mut env: Vec<(EnvVarName, EnvValue)> = plain
      .into_iter()
      .filter_map(|(name, value)| EnvVarName::parse(name).map(|name| (name, EnvValue::Plain(value))))
      .collect();
    let token = self.token.as_ref().and_then(|t| SecretValue::from_bytes(t.as_bytes().to_vec()));
    if let (Some(name), Some(token)) = (EnvVarName::parse("GH_TOKEN"), token) {
      env.push((name, EnvValue::Secret(token)));
    }
    env
  }

  /// 1 ページを取得する。止めている間は呼び出さない。`gh` がレート制限で失敗したら、その終了を見た時刻から
  /// 冷却期限を記録する。
  fn run_query(&mut self, query: &str, variables: &[GhVariable]) -> Result<Vec<u8>, PortError> {
    let now = self.clock.now_secs();
    self.rate.prune(now);
    if self.rate.paused_until(now).is_some() {
      return Err(PortError::new(PortErrorKind::RateLimited, "rate_limit_paused"));
    }
    let outcome = classify_outcome(BoundedProcessRunner::run(&self.spec(query, variables)));
    if outcome.as_ref().is_err_and(|error| error.kind() == PortErrorKind::RateLimited) {
      self.rate.cool_down(self.clock.now_secs(), self.rate_limited_pause);
    }
    outcome
  }

  fn fetch_page<T>(
    &mut self,
    query: &str,
    variables: &[GhVariable],
    parse: impl FnOnce(&[u8]) -> Result<Page<T>, PortError>,
  ) -> Result<Connection<T>, PortError> {
    let page = parse(&self.run_query(query, variables)?)?;
    self.rate.record(page.rate.remaining, page.rate.reset_at);
    Ok(page.connection)
  }

  /// 外側の接続をすべてのページまで集める。
  fn collect_outer<T>(
    &mut self,
    coords: &RepoCoords<'_>,
    query: &str,
    name: &'static str,
    parse: fn(&[u8]) -> Result<Page<T>, PortError>,
  ) -> Result<Vec<T>, PortError> {
    let mut ledger = PaginationLedger::new(name);
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..OUTER_MAX_PAGES {
      let mut variables = coords.variables();
      if let Some(after) = cursor.take() {
        variables.push(GhVariable::Text("endCursor", after));
      }
      let page = self.fetch_page(query, &variables, parse)?;
      ledger.record_page(page.total_count, page.items.len())?;
      items.extend(page.items);
      let Some(next) = page.next_cursor else {
        ledger.finish()?;
        return Ok(items);
      };
      cursor = Some(next);
    }
    Err(ledger.incomplete())
  }

  /// 最初のページを受け取り、入れ子の接続の残りを `Q_MORE` で集める。
  fn complete_nested<T>(
    &mut self,
    coords: &RepoCoords<'_>,
    number: u64,
    target: MoreTarget,
    first: Connection<T>,
    item: ItemParser<T>,
  ) -> Result<Vec<T>, PortError> {
    let mut ledger = PaginationLedger::new(target.name());
    ledger.record_page(first.total_count, first.items.len())?;
    let mut items = first.items;
    let mut cursor = first.next_cursor;
    let mut pages = 1;
    while let Some(after) = cursor {
      if pages >= NESTED_MAX_PAGES {
        return Err(ledger.incomplete());
      }
      let mut variables = coords.variables();
      variables.extend([
        GhVariable::Int("n".to_string(), number),
        GhVariable::Text("endCursor", after),
        GhVariable::Bool("labels", target == MoreTarget::Labels),
        GhVariable::Bool("blockedBy", target == MoreTarget::BlockedBy),
        GhVariable::Bool("closing", target == MoreTarget::Closing),
      ]);
      let page = self.fetch_page(Q_MORE, &variables, |bytes| parse_more_page(bytes, target, item))?;
      ledger.record_page(page.total_count, page.items.len())?;
      items.extend(page.items);
      cursor = page.next_cursor;
      pages += 1;
    }
    ledger.finish()?;
    Ok(items)
  }

  fn complete_issue(
    &mut self,
    coords: &RepoCoords<'_>,
    raw: RawIssue,
    policy: &LabelPolicy,
  ) -> Result<IssueSnapshot, PortError> {
    let number = raw.number.get();
    let labels = self.complete_nested(coords, number, MoreTarget::Labels, raw.labels.clone(), label_item)?;
    let blockers = self.complete_nested(coords, number, MoreTarget::BlockedBy, raw.blocked_by.clone(), blocker_item)?;
    Ok(finish_issue(&raw, &labels, &blockers, policy))
  }

  fn complete_pull_request(
    &mut self,
    repo: &RepoId,
    coords: &RepoCoords<'_>,
    raw: RawPullRequest,
  ) -> Result<PullRequestOutcome, PortError> {
    let number = raw.number.get();
    let closing = self.complete_nested(coords, number, MoreTarget::Closing, raw.closing.clone(), closing_item)?;
    let outcome = finish_pull_request(&raw, closing);
    if let PullRequestOutcome::ClosedUnmerged(closed) = &outcome {
      let entry = (repo.clone(), closed.number);
      if !self.closed_unmerged.contains(&entry) {
        self.closed_unmerged.push(entry);
      }
    }
    Ok(outcome)
  }

  fn fetch_task_chunk(
    &mut self,
    coords: &RepoCoords<'_>,
    issues: &[IssueNumber],
    pr: Option<PrNumber>,
  ) -> Result<(Vec<RawIssue>, Option<RawPullRequest>), PortError> {
    let mut variables = coords.variables();
    for (index, issue) in issues.iter().enumerate() {
      variables.push(GhVariable::Int(format!("i{index}"), issue.get()));
    }
    if let Some(pr) = pr {
      variables.push(GhVariable::Int("pr".to_string(), pr.get()));
    }
    let query = task_query(issues.len(), pr.is_some());
    let page = parse_task_page(&self.run_query(&query, &variables)?, issues.len(), pr.is_some())?;
    self.rate.record(page.rate.remaining, page.rate.reset_at);
    Ok((page.issues, page.pull_request))
  }
}

/// `gh` の結果を分類する。非 0 終了は、stderr の先頭 1 KiB に `rate limit` を含めば `RateLimited`
/// （GraphQL の `errors` を伴っていても）、そうでなく応答に `errors` があれば `Malformed`（Issue の
/// `NOT_FOUND` だけなら `graphql_not_found:issue`）、ほかは `Unavailable`。stderr の本文は詳細に入れない。
fn classify_outcome(outcome: ProcessOutcome) -> Result<Vec<u8>, PortError> {
  match outcome {
    | ProcessOutcome::Exited { truncated: true, .. } => {
      Err(PortError::new(PortErrorKind::Malformed, "gh_output_truncated"))
    },
    | ProcessOutcome::Exited { code: 0, stdout, .. } => Ok(stdout),
    | ProcessOutcome::Exited { code, stdout, stderr, .. } => {
      let head = String::from_utf8_lossy(stderr.get(..STDERR_INSPECT).unwrap_or(&stderr)).to_ascii_lowercase();
      if head.contains("rate limit") {
        return Err(PortError::new(PortErrorKind::RateLimited, &format!("gh_exit:{code}")));
      }
      Err(
        response_errors(&stdout)
          .unwrap_or_else(|| PortError::new(PortErrorKind::Unavailable, &format!("gh_exit:{code}"))),
      )
    },
    | ProcessOutcome::TimedOut => Err(PortError::new(PortErrorKind::Unavailable, "gh_timed_out")),
    | ProcessOutcome::Signaled => Err(PortError::new(PortErrorKind::Unavailable, "gh_signaled")),
    | ProcessOutcome::SpawnFailed(kind) => {
      Err(PortError::new(PortErrorKind::Unavailable, &format!("gh_spawn_failed:{kind:?}")))
    },
  }
}

impl<C: ClockPort> GitHubPort for GitHubGraphQlAdapter<C> {
  fn fetch_repo_snapshot(&mut self, repo: &RepoId) -> Result<RepoSnapshot, PortError> {
    let fetch_started_at = self.clock.now_secs();
    let coords = RepoCoords::of(repo);
    let policy = self.policy(repo)?;
    let raw_issues = self.collect_outer(&coords, Q_ISSUES, "issues", parse_issues_page)?;
    let raw_prs = self.collect_outer(&coords, Q_PRS, "pullRequests", parse_prs_page)?;
    let mut issues = Vec::with_capacity(raw_issues.len());
    for raw in raw_issues {
      issues.push(self.complete_issue(&coords, raw, &policy)?);
    }
    let mut pull_requests = Vec::with_capacity(raw_prs.len());
    for raw in raw_prs {
      if let PullRequestOutcome::Snapshot(snapshot) = self.complete_pull_request(repo, &coords, raw)? {
        pull_requests.push(snapshot);
      }
    }
    Ok(RepoSnapshot { repo: repo.clone(), fetch_started_at, issues, pull_requests })
  }

  fn fetch_task_snapshot(&mut self, request: &TaskSnapshotRequest) -> Result<TaskSnapshot, PortError> {
    let fetch_started_at = self.clock.now_secs();
    let coords = RepoCoords::of(&request.repo);
    let policy = self.policy(&request.repo)?;
    let raw_pr = match request.pr {
      | Some(pr) => self.fetch_task_chunk(&coords, &[], Some(pr))?.1,
      | None => None,
    };
    let (pull_request, closed_unmerged_pr) = match raw_pr {
      | Some(raw) => match self.complete_pull_request(&request.repo, &coords, raw)? {
        | PullRequestOutcome::Snapshot(snapshot) => (Some(snapshot), None),
        | PullRequestOutcome::ClosedUnmerged(closed) => (None, Some(closed)),
      },
      | None => (None, None),
    };
    let mut issues = Vec::with_capacity(request.issues.len());
    for chunk in request.issues.chunks(TASK_QUERY_MAX_ISSUES) {
      for raw in self.fetch_task_chunk(&coords, chunk, None)?.0 {
        issues.push(self.complete_issue(&coords, raw, &policy)?);
      }
    }
    Ok(TaskSnapshot { fetch_started_at, issues, pull_request, closed_unmerged_pr })
  }

  fn rate_limit_remaining(&self) -> Option<u64> {
    self.rate.min_remaining(self.clock.now_secs())
  }
}

impl<C> fmt::Debug for GitHubGraphQlAdapter<C> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("GitHubGraphQlAdapter")
      .field("gh", &self.gh)
      .field("token", &self.token.as_ref().map(|_| "<redacted>"))
      .field("home", &self.home)
      .field("timeout", &self.timeout)
      .field("rate_limited_pause", &self.rate_limited_pause)
      .field("policies", &self.policies)
      .field("rate", &self.rate)
      .field("closed_unmerged", &self.closed_unmerged)
      .finish_non_exhaustive()
  }
}

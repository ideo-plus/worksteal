//! `OrcaPort` の実装（`orca orchestration` CLI と `claude-start-gate`）。

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::super::git::ChildWorktreeLayout;
use super::{OrcaCaller, OrcaVerb, StartGateClient, map_worker_show};
use crate::{
  DispatchId, IdempotencyKey, LookupCause, OrcaPort, OrcaStatusPort, OrcaStatusSample, PortError, PortErrorKind,
  RepoId, SocketPath, StartGateVerdict, StartReceipt, StopReconciliation, WorkerLaunch, WorkerLookup,
  WorktreeAssignment, WorktreePath,
};

const MARKER_PREFIX: &str = "ws-idem:";
const MARKER_DIGEST_BYTES: usize = 12;
const PAGE_LIMIT: &str = "--limit=100";
const MAX_PAGES: usize = 50;
const MAX_AGENT_LEN: usize = 32;
const START_RESPONSE_POINTERS: [&str; 4] =
  ["/dispatchId", "/dispatch/id", "/worker/dispatchId", "/projection/dispatchId"];

/// `OrcaPort` の実装。
///
/// `start_worker` の冪等性（3c-0 の契約、REV36-001）：起動の前に毎回、Run の task 一覧から
/// タスク名に印 `ws-idem:<SHA-256(idempotency_key) の先頭 24 桁>` を空白区切りの 1 語として含む task を探し、
/// worker 一覧でその task の dispatch を探す。印は 32 文字の固定長で題名の先頭に置くので、Orca が題名を 80 文字に
/// 切り詰めても欠けない。作業ツリーの名前やパスでは照合しない（`Existing` の引き継ぎで、同じ作業ツリーに残る旧担当の
/// dispatch を取り違えないため）。一致が 1 件ならそれを返し、印の付いた task が 1 件もなければ起動する。
/// 一覧を取れない・題名を読めない task がある・続きの cursor が無いのに `hasMore` が偽と明示されないページ・
/// ページが尽きない・印の task はあるのに dispatch が無い・dispatch が 2 件以上、のいずれも判別不能として起動せずに
/// `Unavailable` を返す。`worker-start` の応答が JSON でない・dispatch ID を含まないときは、起動した可能性があるので
/// 印の dispatch を探し直し、見つからなければ再試行できる `Unavailable` を返す（再試行は印で二重起動を防ぐ）。
#[derive(Debug, Clone)]
pub struct OrcaCliAdapter {
  caller: OrcaCaller,
  gate: StartGateClient,
  agent: String,
  layouts: BTreeMap<RepoId, ChildWorktreeLayout>,
  control_socket: Option<SocketPath>,
}

impl OrcaCliAdapter {
  /// アダプタを作る。`caller` には Run ID が要る。`agent` は Orca のエージェント ID（`[a-z0-9_-]{1,32}`）。
  pub fn new(caller: OrcaCaller, gate: StartGateClient, agent: &str) -> Result<Self, PortError> {
    if caller.run_id().is_none() {
      return Err(PortError::new(PortErrorKind::Rejected, "orca adapter needs a run id"));
    }
    Self::validate_agent(agent)?;
    Ok(Self { caller, gate, agent: agent.to_string(), layouts: BTreeMap::new(), control_socket: None })
  }

  fn validate_agent(agent: &str) -> Result<(), PortError> {
    let valid = agent.len() <= MAX_AGENT_LEN
      && agent.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
      && agent.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !valid {
      return Err(PortError::new(PortErrorKind::Rejected, "orca agent id must match [a-z0-9][a-z0-9_-]{0,31}"));
    }
    Ok(())
  }

  /// 子作業ツリーの置き場を登録する（`NewChild` の起動先を Git アダプタと同じパスに決める）。
  #[must_use]
  pub fn with_repo(mut self, repo: RepoId, layout: ChildWorktreeLayout) -> Self {
    self.layouts.insert(repo, layout);
    self
  }

  /// ワーカーが `worksteal report-status`・`report-complete` に渡す制御ソケットを起動指示文へ書く（PR #42 CR #14）。
  #[must_use]
  pub fn with_control_socket(mut self, socket: SocketPath) -> Self {
    self.control_socket = Some(socket);
    self
  }

  /// 冪等キーに結び付いた 32 文字の印（タスク名の先頭の 1 語）。
  pub fn idempotency_marker(key: &IdempotencyKey) -> String {
    let digest = Sha256::digest(key.as_str().as_bytes());
    let hex: String = digest.iter().take(MARKER_DIGEST_BYTES).map(|b| format!("{b:02x}")).collect();
    format!("{MARKER_PREFIX}{hex}")
  }

  /// 旧 Run の印と既知の dispatch を照合し、存在するワーカーは終了の観測がある場合だけ返す。
  /// Orca 1.4.309 契約①により、一覧に印が無い場合は未起動確定（`None`）にせず `LookupHeld(Unconfirmed)` で保留する。
  pub fn reconcile_worker(
    caller: &OrcaCaller,
    key: &IdempotencyKey,
    known: Option<&DispatchId>,
  ) -> Result<Option<DispatchId>, PortError> {
    if caller.run_id().is_none() {
      return Err(unavailable("previous run is unknown"));
    }
    let found = match find_marked_dispatch(caller, &Self::idempotency_marker(key), &mut || false).map_err(as_held)? {
      | WorkerLookup::Found(id) => {
        if known.is_some_and(|k| k != &id) {
          return Err(held(LookupCause::Ambiguous, "the recorded dispatch differs from the previous run's listing"));
        }
        Some(id)
      },
      | WorkerLookup::Unconfirmed => match known {
        | Some(known) => Some(known.clone()),
        | None => {
          return Err(held(
            LookupCause::Unconfirmed,
            "the previous run's listing cannot confirm that this launch never started",
          ));
        },
      },
      | WorkerLookup::Absent => match known {
        | Some(_) => {
          return Err(held(LookupCause::Ambiguous, "the recorded dispatch is missing from the previous run"));
        },
        | None => None,
      },
      | WorkerLookup::Interrupted => return Err(unavailable("old run lookup interrupted")),
    };
    if let Some(dispatch) = &found
      && !exited(caller, dispatch)?
    {
      return Err(unavailable("the previous worker has no confirmed exit"));
    }
    Ok(found)
  }

  /// 旧 Run の dispatch 不明の停止について、元の Run の一覧で停止の対象を特定する（B2・Issue #73）。
  pub fn reconcile_stop(caller: &OrcaCaller, key: &IdempotencyKey) -> Result<StopReconciliation, PortError> {
    if caller.run_id().is_none() {
      return Err(unavailable("previous run is unknown"));
    }
    match find_marked_dispatch(caller, &Self::idempotency_marker(key), &mut || false).map_err(as_held)? {
      | WorkerLookup::Found(dispatch) => Ok(if exited(caller, &dispatch)? {
        StopReconciliation::Exited(dispatch)
      } else {
        StopReconciliation::Identified(dispatch)
      }),
      | WorkerLookup::Absent => Ok(StopReconciliation::Absent),
      | WorkerLookup::Unconfirmed => {
        Err(held(LookupCause::Unconfirmed, "the previous run's listing cannot identify the worker to stop"))
      },
      | WorkerLookup::Interrupted => Err(unavailable("old run lookup interrupted")),
    }
  }

  fn worktree_path(&self, launch: &WorkerLaunch) -> Result<WorktreePath, PortError> {
    let repo = match &launch.worktree {
      | WorktreeAssignment::Existing(_) => &launch.repo,
      | WorktreeAssignment::NewChild(plan) => &plan.repo,
    };
    let Some(layout) = self.layouts.get(repo) else {
      return Err(PortError::new(PortErrorKind::Rejected, "repository has no child worktree layout"));
    };
    match &launch.worktree {
      | WorktreeAssignment::Existing(path) if path.within(layout.child_root().as_path()) => Ok(path.clone()),
      | WorktreeAssignment::Existing(_) => {
        Err(PortError::new(PortErrorKind::Rejected, "existing worktree is outside the repository child root"))
      },
      | WorktreeAssignment::NewChild(plan) => layout.child_path(&plan.task, plan.epoch),
    }
  }

  fn launch_args(&self, launch: &WorkerLaunch, marker: &str, agent: &str) -> Result<Vec<OsString>, PortError> {
    let path = self.worktree_path(launch)?;
    let Some(path) = path.as_path().to_str() else {
      return Err(PortError::new(PortErrorKind::Rejected, "worktree path is not UTF-8"));
    };
    let title = format!("{marker} worksteal {} {} e{}", launch.repo, launch.task, launch.epoch.get());
    Ok(vec![
      OsString::from("--spec-file=-"),
      OsString::from(format!("--task-title={title}")),
      OsString::from(format!("--agent={agent}")),
      OsString::from(format!("--model={}", launch.model.as_str())),
      OsString::from(format!("--worktree=path:{path}")),
    ])
  }

  fn send_start(
    &mut self,
    launch: &WorkerLaunch,
    args: Vec<OsString>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<Option<StartReceipt>, PortError> {
    let stdin = Some(self.spec_text(launch).into_bytes());
    if stop() {
      return Ok(None);
    }
    let response = self.caller.orchestration(OrcaVerb::WorkerStart, args, stdin);
    match response {
      | Ok(result) => {
        if let Some(dispatch) = started_dispatch(&result) {
          return Ok(Some(StartReceipt::Direct(dispatch)));
        }
      },
      | Err(error) if matches!(error.kind(), PortErrorKind::Rejected | PortErrorKind::RateLimited) => {
        return Err(error);
      },
      | _ => {},
    }
    if !stop()
      && let Ok(WorkerLookup::Found(dispatch)) = self.lookup_worker(&launch.idempotency_key, None, stop)
    {
      return Ok(Some(StartReceipt::Located(dispatch)));
    }
    Err(PortError::new(PortErrorKind::StartUnconfirmed, "worker-start sent; its dispatch still needs reconciliation"))
  }

  /// ワーカーへ渡す指示文。作業内容は担当タスクの Issue・PR から読ませ、ここには識別子と報告の手順だけを書く
  /// （Issue の本文・秘密は書かない）。
  pub fn spec_text(&self, launch: &WorkerLaunch) -> String {
    let mode = if launch.resume { "再開" } else { "着手" };
    let issues = if launch.issues.is_empty() {
      "なし".to_string()
    } else {
      launch.issues.iter().map(|issue| format!("#{}", issue.get())).collect::<Vec<_>>().join(", ")
    };
    let pr = launch.pr.map_or_else(|| "なし".to_string(), |pr| format!("#{}", pr.get()));
    let socket =
      self.control_socket.as_ref().and_then(|s| s.as_path().to_str()).map(|s| format!(" --socket {}", shell_quote(s)));
    let target = format!(" --repo {} --task {} --epoch {}", launch.repo, launch.task, launch.epoch.get());
    let mut text = format!(
      "worksteal が割り当てたタスクに{mode}してください。\nrepo: {}\ntask: {}\nepoch: {}\nworker: {}\nissues: {issues}\npr: {pr}\n",
      launch.repo,
      launch.task,
      launch.epoch.get(),
      launch.worker.as_str(),
    );
    if let Some(socket) = socket {
      text.push_str(&format!(
        "PR を作ったら `worksteal report-status{socket}{target} --pr <番号>` で報告してください。\n\
         完了したら `worksteal report-complete{socket}{target}` で報告してください。\n"
      ));
    }
    text.push_str(
      "CI・レビューの結果待ちはバックグラウンドの待ち（Monitor など）で行い、手番を終えないでください。\n\
       push は worksteal の pre-push 防護を通るものだけにしてください。\n",
    );
    text
  }
}

fn find_marked_dispatch(
  caller: &OrcaCaller,
  marker: &str,
  stop: &mut dyn FnMut() -> bool,
) -> Result<WorkerLookup, PortError> {
  let tasks = marked_task_ids(caller, marker);
  if stop() {
    return Ok(WorkerLookup::Interrupted);
  }
  let (tasks, partial) = tasks?;
  if tasks.len() > 1 {
    return Err(held(LookupCause::Ambiguous, "more than one task carries the same idempotency marker"));
  }
  if partial {
    return Err(held(LookupCause::Unconfirmed, "task-list has unread pages or incomplete count"));
  }
  if tasks.is_empty() {
    return Ok(WorkerLookup::Unconfirmed);
  }
  match dispatches_of(caller, &tasks, stop) {
    | Err(_) if stop() => Ok(WorkerLookup::Interrupted),
    | result => result,
  }
}

fn marked_task_ids(caller: &OrcaCaller, marker: &str) -> Result<(BTreeSet<String>, bool), PortError> {
  let result = caller.orchestration(OrcaVerb::TaskList, Vec::new(), None)?;
  let Some(tasks) = result.get("tasks").and_then(Value::as_array) else {
    return Err(malformed("task-list without tasks[]"));
  };
  if result.get("runId").and_then(Value::as_str).is_none_or(|run| Some(run) != caller.run_id()) {
    return Err(held(LookupCause::OtherRun, "task-list is not for the requested run"));
  }
  let listed = u64::try_from(tasks.len()).unwrap_or(u64::MAX);
  let partial = has_continuation(&result)
    || result.get("page").is_some_and(has_continuation)
    || result.get("count").is_some_and(|count| count.as_u64().is_none_or(|count| count > listed));
  if result.get("count").and_then(Value::as_u64).is_some_and(|count| count < listed) {
    return Err(malformed("task-list lists more tasks than its count"));
  }
  let mut ids = BTreeSet::new();
  for task in tasks {
    let Some(title) = task.get("title").and_then(Value::as_str) else {
      return Err(malformed("task without a readable title"));
    };
    if title.split_whitespace().any(|word| word == marker) {
      let Some(id) = task.get("id").and_then(Value::as_str) else { return Err(malformed("marked task without id")) };
      if id.is_empty() || !ids.insert(id.to_string()) {
        return Err(malformed("invalid or duplicate marked task id"));
      }
    }
  }
  Ok((ids, partial))
}

fn exited(caller: &OrcaCaller, dispatch: &DispatchId) -> Result<bool, PortError> {
  let args = vec![OsString::from(format!("--dispatch={dispatch}")), OsString::from("--full")];
  let show = caller.orchestration(OrcaVerb::WorkerShow, args, None)?;
  Ok(show.pointer("/projection/liveness/verdict").and_then(Value::as_str) == Some("exited"))
}

fn has_continuation(page: &Value) -> bool {
  page.get("hasMore").is_some_and(|more| more.as_bool() != Some(false))
    || page.get("nextCursor").is_some_and(|cursor| !cursor.is_null() && cursor.as_str() != Some(""))
}

/// 一致が 2 件そろった時点で判別不能が決まるので、残りのページは読まない。
fn dispatches_of(
  caller: &OrcaCaller,
  tasks: &BTreeSet<String>,
  stop: &mut dyn FnMut() -> bool,
) -> Result<WorkerLookup, PortError> {
  let mut found = None;
  let mut cursor: Option<String> = None;
  for _ in 0..MAX_PAGES {
    if stop() {
      return Ok(WorkerLookup::Interrupted);
    }
    let mut args = vec![OsString::from("--full"), OsString::from(PAGE_LIMIT)];
    args.extend(cursor.as_ref().map(|c| OsString::from(format!("--cursor={c}"))));
    let page = caller.orchestration(OrcaVerb::WorkerList, args, None)?;
    let Some(workers) = page.get("workers").and_then(Value::as_array) else {
      return Err(malformed("worker-list without workers[]"));
    };
    if page.pointer("/scope/run").and_then(Value::as_str).is_some_and(|run| Some(run) != caller.run_id()) {
      return Err(held(LookupCause::OtherRun, "worker-list is not scoped to the requested run"));
    }
    for worker in workers {
      if worker.get("runId").and_then(Value::as_str).is_some_and(|run| Some(run) != caller.run_id()) {
        return Err(held(LookupCause::OtherRun, "worker row is not for the requested run"));
      }
      let (Some(task), Some(dispatch)) =
        (worker.get("taskId").and_then(Value::as_str), worker.get("dispatchId").and_then(Value::as_str))
      else {
        return Err(malformed("worker row without taskId or dispatchId"));
      };
      if tasks.contains(task) {
        if found.is_some() {
          return Err(held(LookupCause::Ambiguous, "more than one dispatch carries the same idempotency marker"));
        }
        found = Some(DispatchId::parse(dispatch).map_err(|e| malformed(&e.to_string()))?);
      }
    }
    match next_cursor(&page)? {
      | Some(next) => cursor = Some(next),
      | None => {
        return found
          .map(WorkerLookup::Found)
          .ok_or_else(|| held(LookupCause::Ambiguous, "a marked task exists but its dispatch is not listed yet"));
      },
    }
  }
  Err(held(LookupCause::Unconfirmed, "worker-list did not end within the page limit"))
}

/// 明示された `hasMore=false` だけを最後のページとし、`hasMore=true` なら空でない cursor を求める。
fn next_cursor(page: &Value) -> Result<Option<String>, PortError> {
  let cursor = page.pointer("/page/nextCursor").and_then(Value::as_str).filter(|c| !c.is_empty());
  match (page.pointer("/page/hasMore").and_then(Value::as_bool), cursor) {
    | (Some(false), _) => Ok(None),
    | (Some(true), Some(next)) => Ok(Some(next.to_string())),
    | (Some(true), None) => Err(held(LookupCause::Unconfirmed, "worker-list hasMore=true without nextCursor")),
    | (None, _) => Err(malformed("worker-list page missing boolean hasMore")),
  }
}

fn started_dispatch(result: &Value) -> Option<DispatchId> {
  START_RESPONSE_POINTERS
    .iter()
    .find_map(|pointer| result.pointer(pointer).and_then(Value::as_str))
    .and_then(|id| DispatchId::parse(id).ok())
}

/// POSIX シェルの単一引用符で囲む（`'` は `'\''` にする）。`work_dir` に空白があっても 1 つの引数のまま渡る。
fn shell_quote(value: &str) -> String {
  format!("'{}'", value.replace('\'', "'\\''"))
}

fn malformed(why: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("orca: {why}"))
}

fn unavailable(why: &str) -> PortError {
  PortError::new(PortErrorKind::Unavailable, &format!("orca: {why}"))
}

fn held(cause: LookupCause, why: &str) -> PortError {
  PortError::new(PortErrorKind::LookupHeld(cause), &format!("orca: {why}"))
}

fn as_held(error: PortError) -> PortError {
  if matches!(error.kind(), PortErrorKind::LookupHeld(_)) {
    error
  } else {
    PortError::new(PortErrorKind::LookupHeld(LookupCause::of(error.kind())), error.detail())
  }
}

impl OrcaPort for OrcaCliAdapter {
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict {
    self.gate.check(repo)
  }

  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError> {
    self.gate.record_start(repo)
  }

  fn record_start_for(&mut self, repo: &RepoId, orca_repo_id: &str) -> Result<(), PortError> {
    self.gate.record_start_for(repo, Some(orca_repo_id))
  }

  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError> {
    self
      .start_worker_until(launch, &mut || false)?
      .map(StartReceipt::into_id)
      .ok_or_else(|| unavailable("launch interrupted"))
  }

  fn start_worker_until(
    &mut self,
    launch: &WorkerLaunch,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<Option<StartReceipt>, PortError> {
    let args = self.launch_args(launch, &Self::idempotency_marker(&launch.idempotency_key), &self.agent)?;
    match self.lookup_worker(&launch.idempotency_key, None, stop)? {
      | WorkerLookup::Found(dispatch) => return Ok(Some(StartReceipt::found_before_start(dispatch, stop()))),
      | WorkerLookup::Interrupted => return Ok(None),
      | WorkerLookup::Unconfirmed => {
        return Err(held(LookupCause::Unconfirmed, "no listed start; absence unconfirmed"));
      },
      | WorkerLookup::Absent => {},
    }
    self.send_start(launch, args, stop)
  }

  fn validate_prepared(&self, launch: &WorkerLaunch, agent: &str) -> Result<(), PortError> {
    Self::validate_agent(agent)?;
    self.launch_args(launch, &Self::idempotency_marker(&launch.idempotency_key), agent).map(|_| ())
  }

  fn start_authorized(
    &mut self,
    launch: &WorkerLaunch,
    agent: &str,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<Option<StartReceipt>, PortError> {
    Self::validate_agent(agent)?;
    let marker = Self::idempotency_marker(&launch.idempotency_key);
    let args = self.launch_args(launch, &marker, agent)?;
    self.send_start(launch, args, stop)
  }

  fn lookup_worker(
    &mut self,
    key: &IdempotencyKey,
    run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<WorkerLookup, PortError> {
    let scoped;
    let caller = if let Some(run) = run {
      scoped = self.caller.clone().with_run(run)?;
      &scoped
    } else {
      &self.caller
    };
    find_marked_dispatch(caller, &Self::idempotency_marker(key), stop).map_err(as_held)
  }

  fn is_worker_exited(&mut self, dispatch: &DispatchId) -> Result<bool, PortError> {
    exited(&self.caller, dispatch)
  }

  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError> {
    let args = vec![OsString::from(format!("--dispatch={dispatch}"))];
    let stopped = self.caller.orchestration(OrcaVerb::WorkerStop, args, None);
    let stop_unknown =
      stopped.as_ref().is_ok_and(|r| r.get("processAction").and_then(Value::as_str) == Some("stop_unknown"))
        || stopped.as_ref().is_err_and(|e| e.detail().contains("stop_unknown"));
    match stopped {
      | Ok(_) if !stop_unknown => Ok(()),
      | outcome => {
        if exited(&self.caller, dispatch).unwrap_or(false) {
          Ok(())
        } else if stop_unknown {
          Err(PortError::new(PortErrorKind::StopUnknown, "worker-stop returned stop_unknown; monitor with worker-show"))
        } else {
          Err(outcome.err().unwrap_or_else(|| unavailable("worker-stop could not prove the agent exited")))
        }
      },
    }
  }
}

impl OrcaStatusPort for OrcaCliAdapter {
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError> {
    let args = vec![OsString::from(format!("--dispatch={dispatch}")), OsString::from("--full")];
    let result = self.caller.orchestration(OrcaVerb::WorkerShow, args, None)?;
    Ok(map_worker_show(&result))
  }
}

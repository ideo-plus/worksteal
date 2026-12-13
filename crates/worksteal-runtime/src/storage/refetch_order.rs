//! 受理済み配送ごとの再取得対象。世代は同じ対象への新着も区別する。
use rusqlite::{Connection, Transaction, params};
use worksteal_domain::{IssueNumber, PrNumber, TimestampSecs};

use super::StoreError;
use super::column_codec::{corrupt, from_sql_int, to_sql_int};
use crate::{RepoId, TaskSnapshotRequest, TaskUlid};

/// 1 配送に対応する対象と、最後に受理した重複対象の世代。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefetchOrder {
  pub delivery: super::WebhookKey,
  pub generation: u64,
  pub received_seq: u64,
  pub required_at: TimestampSecs,
  /// 受理後に別の取得で適用済みになった対象。
  pub issue_required_at: Vec<(TimestampSecs, TimestampSecs)>,
  pub covered_issues: Vec<IssueNumber>,
  pub reassigned_issues: Vec<IssueNumber>,
  pub covered_pr_task: Option<super::PrCoverage>,
  pub issue_owners: Vec<Option<TaskUlid>>,
  pub task: Option<TaskUlid>,
  pub request: TaskSnapshotRequest,
}

impl RefetchOrder {
  pub(crate) fn overlaps(&self, other: &TaskSnapshotRequest) -> bool {
    self.request.repo == other.repo
      && ((other.pr.is_none() && other.issues.is_empty())
        || (self.request.pr.is_none() && self.request.issues.is_empty())
        || (other.pr.is_some() && self.request.pr == other.pr)
        || self.request.issues.iter().any(|n| other.issues.contains(n)))
  }

  pub(crate) fn remember_source_floor(&mut self, snapshot: &crate::RepoSnapshot) -> bool {
    let mut changed = false;
    for (number, (_, floor)) in self.request.issues.iter().zip(&mut self.issue_required_at) {
      if let Some(issue) = snapshot.issues.iter().find(|i| i.number == *number && i.updated_at > *floor) {
        *floor = issue.updated_at;
        changed = true;
      }
    }
    changed
  }

  pub(crate) fn source_floor(&self, n: IssueNumber) -> TimestampSecs {
    self
      .request
      .issues
      .iter()
      .position(|issue| *issue == n)
      .map_or(TimestampSecs::new(0), |i| self.issue_required_at[i].1)
  }

  pub(crate) fn issue_owner(&self, number: IssueNumber) -> Option<&TaskUlid> {
    self.request.issues.iter().position(|n| *n == number).and_then(|i| self.issue_owners[i].as_ref())
  }

  pub(crate) fn accepts_issue_owner(&self, fact: &crate::IssueObservation) -> bool {
    !self.reassigned_issues.contains(&fact.number)
      && self.issue_owner(fact.number).is_none_or(|owner| Some(owner) == fact.task.as_ref())
  }

  pub(crate) fn cover(&mut self, facts: &[crate::IssueObservation], pr: Option<(PrNumber, &TaskUlid)>) {
    for fact in facts {
      if self.request.issues.contains(&fact.number)
        && self.accepts_issue_owner(fact)
        && !self.covered_issues.contains(&fact.number)
      {
        self.covered_issues.push(fact.number);
      }
    }
    if let Some((number, owner)) = pr
      && self.request.pr == Some(number)
      && self.task.as_ref().is_none_or(|expected| expected == owner)
    {
      self.covered_pr_task = Some(super::PrCoverage::Task(owner.clone()));
    }
  }

  pub(crate) fn cover_unlinked_pr(&mut self, number: PrNumber) {
    if self.request.pr == Some(number) && self.task.is_none() {
      self.covered_pr_task = Some(super::PrCoverage::Unlinked);
    }
  }

  pub(crate) fn cover_closed_unmerged_pr(&mut self, number: PrNumber) {
    if self.request.pr == Some(number) {
      self.covered_pr_task = Some(super::PrCoverage::ClosedUnmerged);
    }
  }

  pub(crate) fn satisfied(&self) -> bool {
    self.reassigned_issues.is_empty()
      && (self.request.pr.is_none()
        || match &self.covered_pr_task {
          | Some(super::PrCoverage::Task(owner)) => self.task.as_ref().is_none_or(|expected| expected == owner),
          | Some(super::PrCoverage::Unlinked) => self.task.is_none(),
          | Some(super::PrCoverage::ClosedUnmerged) => true,
          | None => false,
        })
      && self.request.issues.iter().all(|n| self.covered_issues.contains(n))
      && (self.request.pr.is_some() || !self.request.issues.is_empty())
  }

  pub(super) fn write(&self, tx: &Transaction<'_>) -> Result<(), StoreError> {
    let issues: Vec<_> = self.request.issues.iter().copied().map(IssueNumber::get).collect();
    let covered: Vec<_> = self.covered_issues.iter().copied().map(IssueNumber::get).collect();
    tx.execute(
      "INSERT INTO webhook_refetch
        (delivery_id,generation,required_at,repo,task,pr,issues,covered_issues,covered_pr_task,received_seq,issue_required_at,issue_owners,reassigned_issues)
       VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
       ON CONFLICT(delivery_id) DO UPDATE SET generation=excluded.generation,required_at=excluded.required_at,
         covered_issues=excluded.covered_issues,covered_pr_task=excluded.covered_pr_task,issue_required_at=excluded.issue_required_at,reassigned_issues=excluded.reassigned_issues",
      params![
        self.delivery.encode(),
        to_sql_int(self.generation, "generation")?,
        to_sql_int(self.required_at.get(), "required_at")?,
        self.request.repo.as_str(),
        self.task.as_ref().map(TaskUlid::as_str),
        self.request.pr.map(|n| to_sql_int(n.get(), "pr")).transpose()?,
        serde_json::to_string(&issues).map_err(|e| StoreError::payload(&e))?,
        serde_json::to_string(&covered).map_err(|e| StoreError::payload(&e))?,
        self.covered_pr_task.as_ref().map(super::PrCoverage::encode),
        to_sql_int(self.received_seq, "received_seq")?,
        serde_json::to_string(&self.issue_required_at.iter().map(|(received,source)|(received.get(),source.get())).collect::<Vec<_>>()).map_err(|e| StoreError::payload(&e))?,
        serde_json::to_string(&self.issue_owners.iter().map(|id| id.as_ref().map(TaskUlid::as_str)).collect::<Vec<_>>()).map_err(|e| StoreError::payload(&e))?,
        serde_json::to_string(&self.reassigned_issues.iter().copied().map(IssueNumber::get).collect::<Vec<_>>()).map_err(|e| StoreError::payload(&e))?,
      ],
    )?;
    Ok(())
  }

  pub(super) fn read(db: &Connection) -> Result<Vec<Self>, StoreError> {
    let mut query =
      db.prepare("SELECT delivery_id,generation,required_at,repo,task,pr,issues,covered_issues,covered_pr_task,received_seq,issue_required_at,issue_owners,reassigned_issues FROM webhook_refetch ORDER BY rowid")?;
    let mut rows = query.query([])?;
    let mut orders = Vec::new();
    while let Some(row) = rows.next()? {
      orders.push(Self::decode(row)?);
    }
    Ok(orders)
  }

  fn decode(row: &rusqlite::Row<'_>) -> Result<Self, StoreError> {
    let delivery: String = row.get(0)?;

    let request = read_request(row)?;
    let floors: Vec<(u64, u64)> = read_per_issue(row, "issue_required_at", request.issues.len())?;
    let owners: Vec<Option<String>> = read_per_issue(row, "issue_owners", request.issues.len())?;
    let issue_owners = owners.into_iter().map(parse_task).collect::<Result<_, _>>()?;
    Ok(Self {
      issue_required_at: floors.into_iter().map(|(a, b)| (TimestampSecs::new(a), TimestampSecs::new(b))).collect(),
      delivery: super::WebhookKey::decode(&delivery)?,
      received_seq: unsigned(row, 9, "received_seq")?,
      generation: unsigned(row, 1, "generation")?,
      required_at: TimestampSecs::new(unsigned(row, 2, "required_at")?),
      task: read_task(row, 4)?,
      request,
      reassigned_issues: issue_numbers(row, 12)?,
      covered_issues: issue_numbers(row, 7)?,
      covered_pr_task: super::PrCoverage::decode(row.get(8)?)?,
      issue_owners,
    })
  }
}

fn read_per_issue<T: serde::de::DeserializeOwned>(
  row: &rusqlite::Row<'_>,
  column: &'static str,
  count: usize,
) -> Result<Vec<T>, StoreError> {
  let json: String = row.get(column)?;
  let values: Vec<T> = serde_json::from_str(&json).map_err(|e| StoreError::payload(&e))?;
  if values.len() != count {
    return Err(corrupt(column, json));
  }
  Ok(values)
}

fn read_task(row: &rusqlite::Row<'_>, index: usize) -> Result<Option<TaskUlid>, StoreError> {
  parse_task(row.get(index)?)
}

fn parse_task(value: Option<String>) -> Result<Option<TaskUlid>, StoreError> {
  value.map(|s| TaskUlid::parse(&s).map_err(|_| corrupt("task", s))).transpose()
}

fn unsigned(row: &rusqlite::Row<'_>, index: usize, name: &'static str) -> Result<u64, StoreError> {
  from_sql_int(row.get(index)?, name)
}

fn read_request(row: &rusqlite::Row<'_>) -> Result<TaskSnapshotRequest, StoreError> {
  let repo: String = row.get(3)?;
  let pr: Option<i64> = row.get(5)?;
  Ok(TaskSnapshotRequest {
    repo: RepoId::parse(&repo).map_err(|_| corrupt("repo", &repo))?,
    pr: pr.map(|n| PrNumber::new(from_sql_int(n, "pr")?).map_err(|_| corrupt("pr", n))).transpose()?,
    issues: issue_numbers(row, 6)?,
  })
}

fn issue_numbers(row: &rusqlite::Row<'_>, index: usize) -> Result<Vec<IssueNumber>, StoreError> {
  let raw: String = row.get(index)?;
  let values: Vec<u64> = serde_json::from_str(&raw).map_err(|e| StoreError::payload(&e))?;
  values.into_iter().map(|n| IssueNumber::new(n).map_err(|_| corrupt("issues", n))).collect()
}

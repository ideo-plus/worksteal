//! 対象Issueに適用した観測。タスクのライフサイクルとは独立に開閉を記録する。
use rusqlite::{Connection, Transaction, params};
use worksteal_domain::{IssueNumber, TimestampSecs};

use super::StoreError;
use super::column_codec::{corrupt, from_sql_int, to_sql_int};
use crate::{RepoId, TaskUlid};

/// SQLite に確定するリポジトリ内の Issue 一件の状態と鮮度。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueObservation {
  pub repo: RepoId,
  pub number: IssueNumber,
  pub task: Option<TaskUlid>,
  pub closed: bool,
  pub updated_at: TimestampSecs,
  pub fetch_started_at: TimestampSecs,
}

impl IssueObservation {
  pub(crate) fn accepts(&self, issue: &crate::IssueSnapshot, started_at: TimestampSecs, ordered: bool) -> bool {
    self.fetch_started_at <= started_at
      && (self.updated_at < issue.updated_at
        || (self.updated_at == issue.updated_at && (ordered || self.closed == issue.closed)))
  }

  pub(super) fn write(&self, tx: &Transaction<'_>) -> Result<(), StoreError> {
    tx.execute(
      "INSERT INTO issue_observations(repo,number,task,closed,updated_at,fetch_started_at)
      VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(repo,number) DO UPDATE SET task=excluded.task,
      closed=excluded.closed,updated_at=excluded.updated_at,fetch_started_at=excluded.fetch_started_at",
      params![
        self.repo.as_str(),
        to_sql_int(self.number.get(), "number")?,
        self.task.as_ref().map(TaskUlid::as_str),
        self.closed,
        to_sql_int(self.updated_at.get(), "updated_at")?,
        to_sql_int(self.fetch_started_at.get(), "fetch_started_at")?
      ],
    )?;
    Ok(())
  }

  pub(super) fn read(db: &Connection) -> Result<Vec<Self>, StoreError> {
    let mut stmt = db.prepare("SELECT repo,number,task,closed,updated_at,fetch_started_at FROM issue_observations")?;
    let mut rows = stmt.query([])?;
    let mut observations = Vec::new();
    while let Some(row) = rows.next()? {
      observations.push(Self::decode(row)?);
    }
    Ok(observations)
  }
  fn decode(row: &rusqlite::Row<'_>) -> Result<Self, StoreError> {
    let repo: String = row.get(0)?;
    let number = from_sql_int(row.get(1)?, "number")?;
    let task: Option<String> = row.get(2)?;
    Ok(Self {
      repo: RepoId::parse(&repo).map_err(|_| corrupt("repo", repo))?,
      number: IssueNumber::new(number).map_err(|_| corrupt("number", number))?,
      task: task.map(|s| TaskUlid::parse(&s).map_err(|_| corrupt("task", s))).transpose()?,
      closed: row.get(3)?,
      updated_at: TimestampSecs::new(from_sql_int(row.get(4)?, "updated_at")?),
      fetch_started_at: TimestampSecs::new(from_sql_int(row.get(5)?, "fetch_started_at")?),
    })
  }
}

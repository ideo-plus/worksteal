//! `worksteal events` が読み取り専用で読む監査行（`audit_events` の 1 行）。

use rusqlite::{Connection, Row};
use serde_json::{Value, json};

/// 監査表の 1 行。`summary` は書き込み時に秘密と差分本文を除いた JSON の文字列。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEventRow {
  /// 行番号（単調増加。`--since` に渡す）。
  pub id: i64,
  /// 書いた確定の通し番号。
  pub commit_seq: i64,
  /// 起きた時刻（UNIX 秒）。
  pub occurred_at: i64,
  /// 対象リポジトリ。
  pub repo: Option<String>,
  /// 対象タスク（ULID）。
  pub task: Option<String>,
  /// 世代。
  pub epoch: Option<i64>,
  /// 出来事の名前（`TaskAssigned`・`GatewayHostBudgetChanged` など）。
  pub event_type: String,
  /// 要約（JSON の文字列）。
  pub summary: String,
}

impl AuditEventRow {
  /// 1 行の JSON。`summary` は JSON として読めればそのまま埋め込み、読めなければ文字列のまま入れる。
  pub fn to_json(&self) -> Value {
    let summary = serde_json::from_str::<Value>(&self.summary).unwrap_or_else(|_| json!(self.summary));
    json!({
      "id": self.id,
      "commit_seq": self.commit_seq,
      "occurred_at": self.occurred_at,
      "repo": self.repo,
      "task": self.task,
      "epoch": self.epoch,
      "event_type": self.event_type,
      "summary": summary,
    })
  }

  /// `id` の昇順で読む。`since` があればそれより後の先頭から、無ければ末尾から `limit` 行まで。
  pub(super) fn read_all(connection: &Connection, since: Option<i64>, limit: u32) -> rusqlite::Result<Vec<Self>> {
    let columns = "id, commit_seq, occurred_at, repo_id, task_key, epoch, event_type, summary";
    let sql = match since {
      | Some(_) => format!("SELECT {columns} FROM audit_events WHERE id > ?1 ORDER BY id LIMIT ?2"),
      | None => format!(
        "SELECT * FROM (SELECT {columns} FROM audit_events WHERE ?1 IS NULL ORDER BY id DESC LIMIT ?2) ORDER BY id"
      ),
    };
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(rusqlite::params![since, limit], Self::from_row)?;
    rows.collect()
  }

  fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
    Ok(Self {
      id: row.get(0)?,
      commit_seq: row.get(1)?,
      occurred_at: row.get(2)?,
      repo: row.get(3)?,
      task: row.get(4)?,
      epoch: row.get(5)?,
      event_type: row.get(6)?,
      summary: row.get(7)?,
    })
  }
}

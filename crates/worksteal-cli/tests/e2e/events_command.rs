//! `events`：DB が無ければ何も作らずに 0、あれば監査表を読み取り専用で古い順に出す（Issue #93）。

use std::fs;

use crate::support::{ConfigSpec, Scratch, bytes, code, run, seed_leased_tasks, stderr, stdout, write_config};

#[test]
fn events_reads_the_audit_table_read_only_and_reports_a_missing_database_without_creating_it() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let config = config.to_str().expect("utf-8 path");
  let missing = run(&dir, &["events", "--config", config]);
  assert_eq!(code(&missing), 0, "{}", stderr(&missing));
  assert!(stdout(&missing).is_empty());
  assert!(stderr(&missing).contains("has not been created yet"), "{}", stderr(&missing));
  assert!(!dir.join("s/ws.db").exists() && !dir.join("s/ws.db-wal").exists(), "no database file is created");

  seed_leased_tasks(std::path::Path::new(config), &[31]);
  let db = dir.join("s/ws.db");
  let before = bytes(&db);
  let all = run(&dir, &["events", "--config", config, "--limit", "10000"]);
  assert_eq!(code(&all), 0, "{}", stderr(&all));
  let rows: Vec<Vec<String>> =
    stdout(&all).lines().map(|line| line.splitn(8, ' ').map(str::to_string).collect()).collect();
  let types: Vec<&str> = rows.iter().map(|row| row[3].as_str()).collect();
  assert!(types.contains(&"GatewayPoolAdded") && types.contains(&"TaskAssigned"), "{types:?}");
  let ids: Vec<i64> = rows.iter().map(|row| row[0].parse().expect("numeric id")).collect();
  assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "ascending ids: {ids:?}");
  let json = run(&dir, &["events", "--config", config, "--json", "--limit", "10000"]);
  assert_eq!(stdout(&json).lines().count(), ids.len());
  assert!(
    stdout(&json).lines().all(|line| line.starts_with('{') && line.contains("\"summary\":{")),
    "one JSON object per row with the summary embedded: {}",
    stdout(&json)
  );

  let (first, last) = (ids[0], ids[ids.len() - 1]);
  let tail = run(&dir, &["events", "--config", config, "--limit", "1"]);
  assert_eq!(stdout(&tail).lines().count(), 1);
  assert!(stdout(&tail).starts_with(&format!("{last} ")), "the last row: {}", stdout(&tail));
  let after = run(&dir, &["events", "--config", config, "--since", &first.to_string()]);
  let after_ids: Vec<i64> = stdout(&after).lines().filter_map(|line| line.split(' ').next()?.parse().ok()).collect();
  assert_eq!(after_ids, ids[1..].to_vec(), "rows after --since in ascending order");
  assert_eq!(bytes(&db), before, "the database body bytes are unchanged");

  fs::write(dir.join("s/ws.db"), b"not a database").expect("corrupt");
  let broken = run(&dir, &["events", "--config", config]);
  assert_eq!(code(&broken), 3, "{}", stderr(&broken));
}

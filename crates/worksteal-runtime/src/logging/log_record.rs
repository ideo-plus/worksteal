//! 構造化ログの 1 行（JSON）。

use serde_json::{Map, Value, json};

use super::LogEvent;
use crate::{LogLevel, RepoId, TaskUlid};

/// 1 行分の欄。`repo`・`task`・`epoch` は検証済みの識別子、`code`・`port` は固定の名前、`path` は設定の
/// フィールドのパス（`FieldPath` の文字列。値は入れない）だけを入れる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
  /// UNIX 時刻（ミリ秒）。
  pub ts_ms: u64,
  /// 出来事。
  pub event: LogEvent,
  /// 対象リポジトリ。
  pub repo: Option<RepoId>,
  /// 対象タスク。
  pub task: Option<TaskUlid>,
  /// 世代。
  pub epoch: Option<u64>,
  /// 符号（`StaleEpoch`・`CFG_*`・ポートの失敗の種類など）。
  pub code: Option<&'static str>,
  /// 外部の操作口（`gh`・`orca`・`git` など）。
  pub port: Option<&'static str>,
  /// 所要時間。
  pub duration_ms: Option<u64>,
  /// 設定の違反のフィールドのパス（`repositories[0].local_clone_path` など）。
  pub path: Option<String>,
  /// 運用者が取る固定の回復手順（`orca_run_changed` の `acknowledge-orca-run` など。値は入れない）。
  pub remedy: Option<&'static str>,
}

impl LogRecord {
  /// 欄の空いた記録。
  pub const fn new(ts_ms: u64, event: LogEvent) -> Self {
    Self {
      ts_ms,
      event,
      repo: None,
      task: None,
      epoch: None,
      code: None,
      port: None,
      duration_ms: None,
      path: None,
      remedy: None,
    }
  }

  /// 符号を付ける。
  #[must_use]
  pub const fn with_code(mut self, code: &'static str) -> Self {
    self.code = Some(code);
    self
  }

  /// 操作口を付ける。
  #[must_use]
  pub const fn with_port(mut self, port: &'static str) -> Self {
    self.port = Some(port);
    self
  }

  /// 固定の回復手順を付ける。
  #[must_use]
  pub const fn with_remedy(mut self, remedy: &'static str) -> Self {
    self.remedy = Some(remedy);
    self
  }

  /// 設定のフィールドのパスを付ける。
  #[must_use]
  pub fn with_path(mut self, path: String) -> Self {
    self.path = Some(path);
    self
  }

  /// 1 行の JSON（改行なし）。`level` は出来事の既定の重要度。
  pub fn to_json_line(&self) -> String {
    let mut line = Map::new();
    line.insert("ts".into(), json!(self.ts_ms));
    line.insert("level".into(), json!(level_name(self.event.level())));
    line.insert("event".into(), json!(self.event.name()));
    let optional: [(&str, Option<Value>); 8] = [
      ("repo", self.repo.as_ref().map(|r| json!(r.as_str()))),
      ("task", self.task.as_ref().map(|t| json!(t.as_str()))),
      ("epoch", self.epoch.map(|e| json!(e))),
      ("code", self.code.map(|c| json!(c))),
      ("port", self.port.map(|p| json!(p))),
      ("duration_ms", self.duration_ms.map(|d| json!(d))),
      ("path", self.path.as_ref().map(|p| json!(p))),
      ("remedy", self.remedy.map(|r| json!(r))),
    ];
    for (key, value) in optional {
      if let Some(value) = value {
        line.insert(key.into(), value);
      }
    }
    line.insert("msg".into(), json!(self.event.message()));
    Value::Object(line).to_string()
  }
}

/// 出力レベルの名前。
pub(crate) const fn level_name(level: LogLevel) -> &'static str {
  match level {
    | LogLevel::Error => "error",
    | LogLevel::Warn => "warn",
    | LogLevel::Info => "info",
    | LogLevel::Debug => "debug",
    | LogLevel::Trace => "trace",
  }
}

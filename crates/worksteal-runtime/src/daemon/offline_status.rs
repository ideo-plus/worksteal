//! `worksteal status --offline`：デーモンなしで、DB を読み取り専用で読んで制御ソケットの `status` と同じ要約を作る。

use std::path::Path;

use serde_json::Value;

use super::control_route::status;
use super::{DatabasePresence, SecretsNotRead, StartupSequence};
use crate::{ControlErrorCode, RepoId, StartupOutcome};

/// 読み取り専用の状態の要約。
#[derive(Debug, Clone, Copy)]
pub struct OfflineStatus;

impl OfflineStatus {
  /// 設定を検証し（失敗は終了コード 2）、DB を `SQLITE_OPEN_READ_ONLY` で読み（失敗は 3）、要約を返す。DB がまだ
  /// 無ければ、空の初期状態の要約に `"database": "absent"` を添える（DB は作らない）。
  /// 知らないリポジトリは `RepoNotFound`（終了コード 1）。DB にもソケットにも書かない。秘密を読まないので、
  /// `webhook.secret_env`・`polling.token_env` の環境変数が運用者のシェルに無くても検証に通す。
  pub fn read(config_path: &Path, repo: Option<&RepoId>) -> Result<Result<Value, ControlErrorCode>, StartupOutcome> {
    let config = StartupOutcome::validate_config(config_path, &SecretsNotRead)?;
    let (core, presence) = StartupSequence::open_planning(config)?;
    let mut summary = status(&core.view(), repo);
    if let (Ok(Value::Object(fields)), DatabasePresence::Absent) = (&mut summary, presence) {
      fields.insert("database".into(), Value::from("absent"));
    }
    Ok(summary)
  }
}

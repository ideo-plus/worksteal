//! `worksteal status --offline`：デーモンなしで、DB を読み取り専用で読んで制御ソケットの `status` と同じ要約を作る。

use std::path::Path;

use serde_json::Value;

use super::StartupSequence;
use super::control_route::status;
use crate::{ControlErrorCode, EnvLookup, EnvVarName, RepoId, StartupOutcome};

/// 読み取り専用の状態の要約。
#[derive(Debug, Clone, Copy)]
pub struct OfflineStatus;

impl OfflineStatus {
  /// 設定を検証し（失敗は終了コード 2）、DB を `SQLITE_OPEN_READ_ONLY` で読み（失敗は 3）、要約を返す。
  /// 知らないリポジトリは `RepoNotFound`（終了コード 1）。DB にもソケットにも書かない。秘密を読まないので、
  /// `webhook.secret_env`・`polling.token_env` の環境変数が運用者のシェルに無くても検証に通す。
  pub fn read(config_path: &Path, repo: Option<&RepoId>) -> Result<Result<Value, ControlErrorCode>, StartupOutcome> {
    let config = StartupOutcome::validate_config(config_path, &SecretsNotRead)?;
    let core = StartupSequence::open_dry_run(config)?;
    Ok(status(&core.view(), repo))
  }
}

/// 秘密の環境変数を読まない経路の検証で、どの環境変数も設定済みとして扱う。
struct SecretsNotRead;

impl EnvLookup for SecretsNotRead {
  fn is_set(&self, _name: &EnvVarName) -> bool {
    true
  }
}

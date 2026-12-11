//! `worksteal status --offline`：デーモンなしで、DB を読み取り専用で読んで制御ソケットの `status` と同じ要約を作る。

use std::path::Path;

use serde_json::Value;

use super::StartupSequence;
use super::control_route::status;
use crate::{ControlErrorCode, EnvLookup, RepoId, StartupOutcome};

/// 読み取り専用の状態の要約。
#[derive(Debug, Clone, Copy)]
pub struct OfflineStatus;

impl OfflineStatus {
  /// 設定を検証し（失敗は終了コード 2）、DB を `SQLITE_OPEN_READ_ONLY` で読み（失敗は 3）、要約を返す。
  /// 知らないリポジトリは `RepoNotFound`（終了コード 1）。DB にもソケットにも書かない。
  pub fn read(
    config_path: &Path,
    env: &dyn EnvLookup,
    repo: Option<&RepoId>,
  ) -> Result<Result<Value, ControlErrorCode>, StartupOutcome> {
    let config = StartupOutcome::validate_config(config_path, env)?;
    let core = StartupSequence::open_dry_run(config)?;
    Ok(status(&core.view(), repo))
  }
}

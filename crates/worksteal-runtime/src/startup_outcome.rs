//! 起動経路の結果（SC-023・REV28-007）。設定の検証に通るまで DB にもポートにも触れない。

use std::fmt::Write as _;
use std::path::Path;

use worksteal_domain::GlobalHostBudget;

use crate::{
  ConfigReport, ConfigViolation, CoreGateway, EnvLookup, HydrateError, LogEvent, LogRecord, RuntimeCore, SqliteStore,
  StoreError, ValidatedConfig, read_config_bounded,
};

/// 起動を止めたときの終了コード・標準エラーの文・構造化ログの固定の理由・DB を作ったか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupOutcome {
  exit_code: u8,
  stderr: String,
  code: &'static str,
  violations: Vec<ConfigViolation>,
  database_created: bool,
  stop_counts: Option<(u64, u64)>,
}

/// 起動の照合で Orca の Run が替わっていた（REV46-006・REV31-003）。
pub(crate) const ORCA_RUN_CHANGED: &str = "orca_run_changed";

/// `orca_run_changed` の回復手順（REV47-001・REV31-003）。固定の文で、パスも値も入れない。
const ORCA_RUN_CHANGED_REMEDY: &str = "worker stops of the recorded run stay suspended while the service is stopped; \
                                       stop the service (launchctl bootout), run worksteal acknowledge-orca-run \
                                       --config <path>, then start it again (launchctl bootstrap)";

impl StartupOutcome {
  /// 設定の違反で止めた（終了コード 2、違反ごとに `<コード> <パス>: <理由>` の 1 行）。DB は作らない。
  pub fn config_rejected(violations: &[ConfigViolation]) -> Self {
    let mut stderr = String::new();
    for violation in violations {
      let _ = writeln!(stderr, "{} {}: {}", violation.code(), violation.path(), violation.message());
    }
    let code = violations.first().map_or("CFG_INVALID", |violation| violation.code().as_str());
    Self {
      exit_code: exit_code(ConfigReport::EXIT_CODE),
      stderr,
      code,
      violations: violations.to_vec(),
      database_created: false,
      stop_counts: None,
    }
  }

  /// 実行環境の異常で止めた（終了コード 3、固定の理由 1 行。`code` は構造化ログの固定の識別子。DB を作ったかを添える）。
  pub fn runtime_failure(code: &'static str, reason: &str, database_created: bool) -> Self {
    Self {
      exit_code: 3,
      stderr: format!("worksteal: {reason}\n"),
      code,
      violations: Vec::new(),
      database_created,
      stop_counts: None,
    }
  }

  /// 記録済みの Run と異なるため起動を止めた（REV46-006・REV31-003・D1）。
  pub fn orca_run_changed(stop_counts: Option<(u64, u64)>) -> Self {
    let reason = match stop_counts {
      | Some((pending, identified)) => format!(
        "the orca run changed; worker stops of the recorded run stay suspended while the service is stopped ({pending} \
         worker stops wait for the recorded run, {identified} identified worker stops of a previous run still hold new \
         launches); stop the service (launchctl bootout), run `worksteal acknowledge-orca-run --config <path>`, then \
         start it again (launchctl bootstrap)"
      ),
      | None => "the orca run changed; worker stops of the recorded run stay suspended while the service is stopped \
                 (an unknown number of worker stops); stop the service (launchctl bootout), run `worksteal \
                 acknowledge-orca-run --config <path>`, then start it again (launchctl bootstrap)"
        .to_string(),
    };
    Self {
      exit_code: 3,
      stderr: format!("worksteal: {reason}\n"),
      code: ORCA_RUN_CHANGED,
      violations: Vec::new(),
      database_created: true,
      stop_counts,
    }
  }

  pub(crate) fn incomplete_wal() -> Self {
    Self::runtime_failure("incomplete_wal", &StoreError::IncompleteWal.to_string(), false)
  }

  /// 構造化ログ（`StartupFailed` の `code`）に入れる固定の識別子。設定の違反なら最初の違反の `CFG_*`。
  pub const fn code(&self) -> &'static str {
    self.code
  }

  /// 構造化ログの `StartupFailed` の行。設定の違反なら違反ごとに `code`（`CFG_*`）と `path` を持つ 1 行、
  /// それ以外は固定の `code` の 1 行（RR46-005。値も理由の文も入れない）。
  pub fn log_records(&self, ts_ms: u64) -> Vec<LogRecord> {
    let failed = LogRecord::new(ts_ms, LogEvent::StartupFailed);
    if self.violations.is_empty() {
      let failed = failed.with_code(self.code);
      return vec![match self.code {
        | ORCA_RUN_CHANGED => {
          let record = failed.with_remedy(ORCA_RUN_CHANGED_REMEDY);
          match self.stop_counts {
            | Some((pending, identified)) => record.with_stop_counts(pending, identified),
            | None => record,
          }
        },
        | _ => failed,
      }];
    }
    self
      .violations
      .iter()
      .map(|violation| failed.clone().with_code(violation.code().as_str()).with_path(violation.path().to_string()))
      .collect()
  }

  /// 終了コード。
  pub const fn exit_code(&self) -> u8 {
    self.exit_code
  }

  /// 標準エラーへ出す文。
  pub fn stderr(&self) -> &str {
    &self.stderr
  }

  /// DB ファイルを作ったか。
  pub const fn database_created(&self) -> bool {
    self.database_created
  }

  /// 設定ファイルを有界読込して検証する（Fail-First。DB・ポートには触れない）。
  pub fn validate_config(path: &Path, env: &dyn EnvLookup) -> Result<ValidatedConfig, Self> {
    let bytes = read_config_bounded(path).map_err(|violation| Self::config_rejected(&[violation]))?;
    ValidatedConfig::from_yaml(&bytes, env).map_err(|report| Self::config_rejected(report.violations()))
  }

  /// 検証に通った設定で DB を開き、状態を復元して核を組む。`host_budget` は割当を止める安全側の値を渡す。
  pub fn boot(
    path: &Path,
    env: &dyn EnvLookup,
    host_budget: GlobalHostBudget,
  ) -> Result<RuntimeCore<SqliteStore>, Self> {
    let config = Self::validate_config(path, env)?;
    Self::open(config, host_budget)
  }

  /// 検証済みの設定で DB を開き、スキーマ指紋の確認・hydrate・`WellFormed` を経て核を組む（失敗は終了コード 3）。
  pub fn open(config: ValidatedConfig, host_budget: GlobalHostBudget) -> Result<RuntimeCore<SqliteStore>, Self> {
    let store = Self::open_database(&config)?;
    Self::hydrate(config, store, host_budget)
  }

  /// 検証済みの設定の DB を開く（スキーマ指紋の確認まで。失敗は終了コード 3）。
  pub fn open_database(config: &ValidatedConfig) -> Result<SqliteStore, Self> {
    let db_path = config.database_path();
    SqliteStore::open(&db_path, config.storage().busy_timeout_ms).map_err(|e| store_failed(&e))
  }

  /// 開いた DB から状態を復元し、`WellFormed` を確かめて核を組む（失敗は終了コード 3）。
  pub fn hydrate(
    config: ValidatedConfig,
    store: SqliteStore,
    host_budget: GlobalHostBudget,
  ) -> Result<RuntimeCore<SqliteStore>, Self> {
    let input = store.load().map_err(|e| store_failed(&e))?;
    let shell = store.load_shell().map_err(|e| store_failed(&e))?;
    let gateway = CoreGateway::hydrate(input, host_budget).map_err(|e| hydrate_failed(&e))?;
    Ok(RuntimeCore::new(gateway, store, config, shell))
  }
}

fn store_failed(error: &StoreError) -> StartupOutcome {
  if matches!(error, StoreError::IncompleteWal) {
    return StartupOutcome::incomplete_wal();
  }
  StartupOutcome {
    exit_code: error.exit_code(),
    stderr: format!("{error}\n"),
    code: "store_failed",
    violations: Vec::new(),
    database_created: true,
    stop_counts: None,
  }
}

fn hydrate_failed(error: &HydrateError) -> StartupOutcome {
  StartupOutcome {
    exit_code: error.exit_code(),
    stderr: format!("{error}\n"),
    code: "hydrate_failed",
    violations: Vec::new(),
    database_created: true,
    stop_counts: None,
  }
}

fn exit_code(code: i32) -> u8 {
  u8::try_from(code).unwrap_or(1)
}

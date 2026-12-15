//! 解析済みのサブコマンド。

use std::path::PathBuf;

use worksteal_runtime::{ControlCommand, DaemonEffects, IdempotencyKey, RepoId};

use super::ControlTarget;

/// 20 サブコマンド（ソケット経由の 13 は `Control`・`Status` にまとまる）と使い方の表示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
  /// `--help`：使い方を標準出力へ書いて 0。
  Help,
  /// `--version` / `-V`：バージョンを標準出力へ書いて 0。
  Version,
  /// `daemon --config <path> [--observe | --dry-run]`。
  Daemon {
    /// 設定ファイル。
    config: PathBuf,
    /// CLI で指定した副作用の段階（`--observe`・`--dry-run`。無ければ `Production`）。
    effects: DaemonEffects,
  },
  /// 制御ソケットへ 1 要求を送るサブコマンド（`enqueue` … `report-status`、`status` を除く）。
  Control {
    /// ソケットの指定。
    target: ControlTarget,
    /// 送る要求。
    command: ControlCommand,
  },
  /// `status [--repo] [--json] [--offline --config <path>] [--observe | --dry-run]`。
  Status {
    /// ソケットの指定（`--offline` のときは `config` だけを使う）。
    target: ControlTarget,
    /// 対象リポジトリ。
    repo: Option<RepoId>,
    /// JSON 1 行で出す。
    json: bool,
    /// デーモンなしで DB を読み取り専用で読む。
    offline: bool,
  },
  /// `validate-config --config <path> [--json] [--production]`。
  ValidateConfig {
    /// 設定ファイル。
    config: PathBuf,
    /// JSON 1 行で出す。
    json: bool,
    /// 本番モードの前提も確かめる。
    production: bool,
  },
  /// `doctor --config <path> [--json]`。
  Doctor {
    /// 設定ファイル。
    config: PathBuf,
    /// JSON 1 行で出す。
    json: bool,
  },
  /// `launchd-plist --config <path> --binary <abs path> --path <PATH>`。
  LaunchdPlist {
    /// 設定ファイル（絶対パス）。
    config: PathBuf,
    /// `worksteal` の実行ファイル（絶対パス）。
    binary: PathBuf,
    /// plist の `PATH`（必須。`orca`・`gh` を解決できる検索パス。REV47-012）。
    path: String,
  },
  /// `acknowledge-orca-run --config <path> [--json]`（デーモン停止中のオフラインの回復。REV47-001）。
  AcknowledgeOrcaRun {
    /// 設定ファイル。
    config: PathBuf,
    /// JSON 1 行で出す。
    json: bool,
  },
  /// `confirm-not-started --config <path> --key <idempotency-key> [--dry-run] [--json]`（Issue #73 案 1a）。
  ConfirmNotStarted {
    /// 設定ファイル。
    config: PathBuf,
    /// 1 件明示指定の冪等キー。
    key: IdempotencyKey,
    /// 副作用 0 の事前確認。
    dry_run: bool,
    /// JSON 1 行で出す。
    json: bool,
  },
  /// `events --config <path> [--since <id>] [--limit <n>] [--json]`（監査表の読み取り専用の表示）。
  Events {
    /// 設定ファイル。
    config: PathBuf,
    /// この `id` より後の行から読む（無ければ末尾の `limit` 行）。
    since: Option<i64>,
    /// 読む行数の上限。
    limit: u32,
    /// JSON 1 行ずつで出す。
    json: bool,
  },
}

//! `daemon` 節の検証済み設定。

use worksteal_domain::DurationSecs;

use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;
use super::{ConfigErrorCode, DaemonMode, LogFormat, LogLevel};
use crate::SocketPath;

const KEYS: &[&str] = &["mode", "work_dir", "log_level", "log_format", "dry_run", "tick_interval_sec"];

/// デーモンの常駐形態・作業ディレクトリ・ログ・周期の設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DaemonSettings {
  /// 常駐形態（再読込不可）。
  pub mode: DaemonMode,
  /// ソケット・ロック・ログの置き場（再読込不可）。
  pub work_dir: String,
  /// ログ出力レベル（ホット再読込可）。
  pub log_level: LogLevel,
  /// ログ出力形式。
  pub log_format: LogFormat,
  /// 副作用を実行しない dry-run（CLI `--dry-run` が優先）。
  pub dry_run: bool,
  /// イベントループの周期（`1..=300` 秒）。
  pub tick_interval_sec: DurationSecs,
}

impl DaemonSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "daemon", KEYS);
    let mode = section.choice(ctx, "mode", DaemonMode::Launchd, DaemonMode::CHOICES);
    let work_dir = section.text(ctx, "work_dir", None, false).filter(|dir| match SocketPath::for_work_dir(dir) {
      | Ok(_) => true,
      | Err(len) => {
        let message = format!(
          "work_dir + `/{}` is {len} bytes; the unix socket path must fit in {} bytes",
          SocketPath::DRY_RUN_FILE_NAME,
          SocketPath::MAX_BYTES
        );
        ctx.reject(ConfigErrorCode::SocketPathTooLong, section.path("work_dir"), message);
        false
      },
    });
    let log_level = section.choice(ctx, "log_level", LogLevel::Info, LogLevel::CHOICES);
    let log_format = section.choice(ctx, "log_format", LogFormat::Json, LogFormat::CHOICES);
    let dry_run = section.boolean(ctx, "dry_run", false);
    let tick = section.integer(ctx, "tick_interval_sec", IntSpec { min: 1, max: 300, default: Some(10) });
    Some(Self {
      mode: mode?,
      work_dir: work_dir?,
      log_level: log_level?,
      log_format: log_format?,
      dry_run: dry_run?,
      tick_interval_sec: DurationSecs::new(tick?),
    })
  }
}

impl DaemonSettings {
  /// 制御ソケットの場所（検証で長さを確かめ済み。上限を超える値はここまで来ない）。
  pub fn socket_path(&self) -> Option<SocketPath> {
    SocketPath::for_work_dir(&self.work_dir).ok()
  }

  /// `--dry-run` のデーモンの制御ソケットの場所（本番と別名）。
  pub fn dry_run_socket_path(&self) -> Option<SocketPath> {
    SocketPath::dry_run_for_work_dir(&self.work_dir).ok()
  }
}

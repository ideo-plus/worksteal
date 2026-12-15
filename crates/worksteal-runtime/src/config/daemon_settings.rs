//! `daemon` 節の検証済み設定。

use worksteal_domain::DurationSecs;

use super::escalation_settings::ADDRESSABLE;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;
use super::yaml_prescan::prescan;
use super::{ConfigErrorCode, DaemonEffects, DaemonMode, EscalationSettings, FieldPath, LogFormat, LogLevel};
use crate::{EnvSnapshot, SocketPath};

const KEYS: &[&str] =
  &["mode", "work_dir", "log_level", "log_format", "effects", "tick_interval_sec", "operations_bot"];

/// デーモンの常駐形態・作業ディレクトリ・ログ・周期の設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DaemonSettings {
  /// 宛先を欠く停止命令の明示運用先。
  pub operations_bot: Option<String>,
  /// 常駐形態（再読込不可）。
  pub mode: DaemonMode,
  /// ソケット・ロック・ログの置き場（再読込不可）。
  pub work_dir: String,
  /// ログ出力レベル（ホット再読込可）。
  pub log_level: LogLevel,
  /// ログ出力形式。
  pub log_format: LogFormat,
  /// 副作用の段階（CLI の `--observe`・`--dry-run` と合成して厳しい方を採る。再読込不可）。
  pub effects: DaemonEffects,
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
    let effects = section.choice(ctx, "effects", DaemonEffects::Production, DaemonEffects::CHOICES);
    let tick = section.integer(ctx, "tick_interval_sec", IntSpec { min: 1, max: 300, default: Some(10) });
    let operations_bot = section.optional_text(ctx, "operations_bot", false).filter(|value| match value {
      | Some(name) if !EscalationSettings::is_addressable_bot(name) => {
        ctx.reject(ConfigErrorCode::InvalidFormat, section.path("operations_bot"), ADDRESSABLE);
        false
      },
      | _ => true,
    });
    Some(Self {
      operations_bot: operations_bot?,
      mode: mode?,
      work_dir: work_dir?,
      log_level: log_level?,
      log_format: log_format?,
      effects: effects?,
      tick_interval_sec: DurationSecs::new(tick?),
    })
  }
}

impl DaemonSettings {
  /// CLI がソケットの場所を決めるために、設定ファイルから `daemon.work_dir` だけを読む（設定の全体は検証しない。
  /// 環境変数も読まない）。`work_dir` が文字列でない・ない・ソケットのパスが長すぎるときは `None`。
  pub fn work_dir_from_yaml(input: &[u8]) -> Option<String> {
    let (root, _) = prescan(input).ok()?;
    let env = EnvSnapshot::default();
    let mut ctx = ValidationContext::new(&env, Vec::new());
    let reader = MappingReader::open(&mut ctx, Some(&root), FieldPath::root(), &["daemon"]);
    let section = reader.section(&mut ctx, "daemon", KEYS);
    section.text(&mut ctx, "work_dir", None, false).filter(|dir| SocketPath::for_work_dir(dir).is_ok())
  }

  /// CLI が `--config` から制御ソケットを決めるために、`daemon.work_dir` と `daemon.effects` だけを読む（設定の全体は
  /// 検証しない）。`effects` の段階のデーモンのソケットを返す。どちらかが読めなければ `None`。
  pub fn control_socket_from_yaml(input: &[u8]) -> Option<SocketPath> {
    let (root, _) = prescan(input).ok()?;
    let env = EnvSnapshot::default();
    let mut ctx = ValidationContext::new(&env, Vec::new());
    let reader = MappingReader::open(&mut ctx, Some(&root), FieldPath::root(), &["daemon"]);
    let section = reader.section(&mut ctx, "daemon", KEYS);
    let work_dir = section.text(&mut ctx, "work_dir", None, false)?;
    let effects = section.choice(&mut ctx, "effects", DaemonEffects::Production, DaemonEffects::CHOICES)?;
    SocketPath::for_effects(&work_dir, effects).ok()
  }

  /// 制御ソケットの場所（検証で長さを確かめ済み。上限を超える値はここまで来ない）。
  pub fn socket_path(&self) -> Option<SocketPath> {
    SocketPath::for_work_dir(&self.work_dir).ok()
  }

  /// 副作用の段階ごとの制御ソケットの場所（本番・観測モード・dry-run で別名）。
  pub fn socket_path_for(&self, effects: DaemonEffects) -> Option<SocketPath> {
    SocketPath::for_effects(&self.work_dir, effects).ok()
  }
}

#[cfg(test)]
mod tests {
  use super::DaemonSettings;
  use crate::{ConfigErrorCode, DaemonEffects, EnvSnapshot, ValidatedConfig};

  #[test]
  fn work_dir_is_read_without_validating_the_rest() {
    let yaml = b"schema_version: 9\ndaemon:\n  work_dir: /var/ws\nwebhook:\n  secret_env: UNSET_ANYWHERE\nextra: 1\n";
    assert_eq!(DaemonSettings::work_dir_from_yaml(yaml).as_deref(), Some("/var/ws"));
    for broken in
      [&b"daemon: 3\n"[..], b"daemon:\n  work_dir: [a]\n", b"other: 1\n", b"{", b"daemon:\n  work_dir: ''\n"]
    {
      assert_eq!(DaemonSettings::work_dir_from_yaml(broken), None, "{}", String::from_utf8_lossy(broken));
    }
    let long = format!("daemon:\n  work_dir: /{}\n", "a".repeat(120));
    assert_eq!(DaemonSettings::work_dir_from_yaml(long.as_bytes()), None);
  }

  #[test]
  fn the_control_socket_follows_daemon_effects() {
    let socket = |yaml: &str| {
      DaemonSettings::control_socket_from_yaml(yaml.as_bytes()).map(|s| s.as_path().to_string_lossy().into_owned())
    };
    assert_eq!(socket("daemon:\n  work_dir: /var/ws\n").as_deref(), Some("/var/ws/worksteal.sock"));
    for (effects, file) in
      [("production", "worksteal.sock"), ("observe", "worksteal.observe.sock"), ("dry_run", "worksteal.dry-run.sock")]
    {
      let yaml = format!("daemon:\n  work_dir: /var/ws\n  effects: {effects}\n");
      assert_eq!(socket(&yaml), Some(format!("/var/ws/{file}")), "{effects}");
    }
    assert_eq!(socket("daemon:\n  work_dir: /var/ws\n  effects: maybe\n"), None);
    assert_eq!(socket("daemon:\n  effects: dry_run\n"), None);
  }

  #[test]
  fn effects_takes_three_stages_and_the_old_dry_run_key_is_unknown() {
    let env = EnvSnapshot::from_names(["WORKSTEAL_WEBHOOK_SECRET"]);
    let render = |line: &str| {
      format!(
        "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\n{line}\
         storage:\n  sqlite_path: /var/lib/worksteal/s.db\nwebhook:\n  secret_env: WORKSTEAL_WEBHOOK_SECRET\n\
         repositories:\n  - repo: o/r\n    orca_repo_id: 00000000-0000-4000-8000-000000000000\n    \
         local_clone_path: /srv/repos/r0\n    lieutenant_bot: lieutenant\n    max_workers: 1\n    \
         allowed_agents: [claude]\n    allowed_models: [claude-opus-5-5]\n"
      )
    };
    for (line, expected) in [
      ("", DaemonEffects::Production),
      ("  effects: production\n", DaemonEffects::Production),
      ("  effects: observe\n", DaemonEffects::Observe),
      ("  effects: dry_run\n", DaemonEffects::DryRun),
    ] {
      let config = ValidatedConfig::from_yaml(render(line).as_bytes(), &env).expect("valid effects");
      assert_eq!(config.daemon().effects, expected, "{line:?}");
    }
    let enum_report = ValidatedConfig::from_yaml(render("  effects: dry-run\n").as_bytes(), &env).expect_err("enum");
    assert!(enum_report.contains(ConfigErrorCode::InvalidEnum, "daemon.effects"), "{enum_report}");
    let old = ValidatedConfig::from_yaml(render("  dry_run: true\n").as_bytes(), &env).expect_err("old key");
    assert!(old.contains(ConfigErrorCode::UnknownField, "daemon.dry_run"), "{old}");
  }

  #[test]
  fn operations_bot_rejects_unaddressable_bot_names_fail_first() {
    let env = EnvSnapshot::from_names(["WORKSTEAL_WEBHOOK_SECRET"]);
    let render = |name: &str| {
      format!(
        "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\n  operations_bot: {}\n\
         storage:\n  sqlite_path: /var/lib/worksteal/s.db\nwebhook:\n  secret_env: WORKSTEAL_WEBHOOK_SECRET\n\
         repositories:\n  - repo: o/r\n    orca_repo_id: 00000000-0000-4000-8000-000000000000\n    \
         local_clone_path: /srv/repos/r0\n    lieutenant_bot: lieutenant\n    max_workers: 1\n    \
         allowed_agents: [antigravity]\n    allowed_models: [gemini-4-neon-medium]\n    \
         forbidden_models: [\"*high*\"]\n",
        serde_json::to_string(name).expect("yaml string")
      )
    };
    let max_ok = "a".repeat(64);
    for valid in ["worksteal-ops", "Orca-Bot_1", "運用ボット", max_ok.as_str()] {
      let config = ValidatedConfig::from_yaml(render(valid).as_bytes(), &env).expect("valid operations_bot");
      assert_eq!(config.daemon().operations_bot.as_deref(), Some(valid));
    }
    let too_long = "a".repeat(65);
    for invalid in ["-ops", "ops bot", "tab\tbot", "line\nbot", "\u{7f}bot", too_long.as_str()] {
      let report = ValidatedConfig::from_yaml(render(invalid).as_bytes(), &env).expect_err("invalid operations_bot");
      assert!(report.contains(ConfigErrorCode::InvalidFormat, "daemon.operations_bot"), "{invalid:?}: {report}");
    }
  }
}

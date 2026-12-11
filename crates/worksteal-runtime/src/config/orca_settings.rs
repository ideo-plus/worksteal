//! `orca` 節の検証済み設定。

use super::ConfigErrorCode;
use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;
use crate::OrcaCaller;

const KEYS: &[&str] = &["start_gate_command", "caller_handle"];

/// Orca ワーカー起動に関する設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrcaSettings {
  /// ワーカー起動前に呼ぶ起動可否判定コマンド（未設定ならゲートなし）。
  pub start_gate_command: Option<String>,
  /// `orca orchestration` の `--from` に渡す呼び出し元ハンドル（N2）。省略できるが、本番モードのデーモンは
  /// 起動時に必須として検査する（`--dry-run` と `validate-config` では要らない）。
  pub caller_handle: Option<String>,
}

impl OrcaSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "orca", KEYS);
    let start_gate_command = section.optional_text(ctx, "start_gate_command", false);
    let caller_handle = section.optional_text(ctx, "caller_handle", false).and_then(|handle| match handle {
      | Some(value) if !OrcaCaller::is_valid_handle(&value) => {
        ctx.reject(
          ConfigErrorCode::InvalidFormat,
          section.path("caller_handle"),
          "caller_handle must be 1..=128 printable ASCII bytes without spaces and must not start with `-`",
        );
        None
      },
      | other => Some(other),
    });
    Some(Self { start_gate_command: start_gate_command?, caller_handle: caller_handle? })
  }
}

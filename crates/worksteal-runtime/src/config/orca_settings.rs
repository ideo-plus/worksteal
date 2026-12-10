//! `orca` 節の検証済み設定。

use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["start_gate_command"];

/// Orca ワーカー起動に関する設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrcaSettings {
  /// ワーカー起動前に呼ぶ起動可否判定コマンド（未設定ならゲートなし）。
  pub start_gate_command: Option<String>,
}

impl OrcaSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "orca", KEYS);
    let start_gate_command = section.optional_text(ctx, "start_gate_command", false)?;
    Some(Self { start_gate_command })
  }
}

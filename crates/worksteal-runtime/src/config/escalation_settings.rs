//! `repositories[].escalation` 節の検証済み設定。

use super::EscalationChannel;
use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["target_bot", "channel", "include_diff_summary"];

/// `Escalated` 時の担当中将への通知設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EscalationSettings {
  /// 通知先ボット（既定は `lieutenant_bot`）。
  pub target_bot: String,
  /// 通知経路。
  pub channel: EscalationChannel,
  /// 差分要約を添えるか。
  pub include_diff_summary: bool,
}

impl EscalationSettings {
  pub(crate) fn read(
    ctx: &mut ValidationContext<'_>,
    repo: &MappingReader<'_>,
    lieutenant: Option<&str>,
  ) -> Option<Self> {
    let section = repo.section(ctx, "escalation", KEYS);
    let target_bot = section.text(ctx, "target_bot", Some(lieutenant.unwrap_or_default()), false);
    let channel = section.choice(ctx, "channel", EscalationChannel::OrcaMail, EscalationChannel::CHOICES);
    let include = section.boolean(ctx, "include_diff_summary", true);
    Some(Self { target_bot: target_bot?, channel: channel?, include_diff_summary: include? })
  }
}

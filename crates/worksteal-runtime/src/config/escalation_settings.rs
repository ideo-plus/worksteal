//! `repositories[].escalation` 節の検証済み設定。

use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;
use super::{ConfigErrorCode, EscalationChannel};

const KEYS: &[&str] = &["target_bot", "channel", "include_diff_summary"];
const MAX_BOT_NAME_CHARS: usize = 64;
pub(super) const ADDRESSABLE: &str =
  "must be 1..=64 characters, must not start with `-`, and must not contain whitespace or control characters";
const DEFAULTED_ADDRESSABLE: &str = "is the default escalation.target_bot, so it must be 1..=64 characters, must not \
                                     start with `-`, and must not contain whitespace or control characters";

/// `Escalated` 時の担当 Orca Bot への通知設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EscalationSettings {
  /// 通知先 Orca Bot（既定は `lieutenant_bot`）。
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
    let explicit = section.child("target_bot").is_some();
    let target_bot = section.text(ctx, "target_bot", Some(lieutenant.unwrap_or_default()), false);
    if let Some(name) = &target_bot
      && (explicit || lieutenant.is_some())
      && !Self::is_addressable_bot(name)
    {
      let (path, message) = if explicit {
        (section.path("target_bot"), ADDRESSABLE)
      } else {
        (repo.path("lieutenant_bot"), DEFAULTED_ADDRESSABLE)
      };
      ctx.reject(ConfigErrorCode::InvalidFormat, path, message);
      return None;
    }
    let channel = section.choice(ctx, "channel", EscalationChannel::OrcaMail, EscalationChannel::CHOICES);
    let include = section.boolean(ctx, "include_diff_summary", true);
    Some(Self { target_bot: target_bot?, channel: channel?, include_diff_summary: include? })
  }

  /// `orca orchestration send --to=bot:<name>` で宛先にできる名前か（設定の検証と送信の両方がこれを使う）。
  /// 1〜64 文字で、`-` で始まらず、空白・制御文字を含まない Orca Bot の名前（非 ASCII 文字を含む名前も許す）。
  pub fn is_addressable_bot(name: &str) -> bool {
    let chars = name.chars().count();
    (1..=MAX_BOT_NAME_CHARS).contains(&chars)
      && !name.starts_with('-')
      && !name.chars().any(|c| c.is_whitespace() || c.is_control())
  }
}

//! `repositories[].worktree` 節の検証済み設定。

use worksteal_domain::WorktreePolicy;

use super::ConfigErrorCode;
use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["unpushed_diff_policy", "child_worktree_prefix"];
const POLICIES: &[(&str, WorktreePolicy)] =
  &[("handover_or_escalate", WorktreePolicy::HandoverOrEscalate), ("escalate_only", WorktreePolicy::EscalateOnly)];
const MAX_PREFIX_LEN: usize = 32;

/// 作業ツリーの引き継ぎ方針と child worktree の命名。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WorktreeSettings {
  /// 未 push 差分が残るときの扱い。
  pub unpushed_diff_policy: WorktreePolicy,
  /// child worktree 名の接頭辞（`[a-z0-9_-]{1,32}`）。
  pub child_worktree_prefix: String,
}

impl WorktreeSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>) -> Option<Self> {
    let section = repo.section(ctx, "worktree", KEYS);
    let policy = section.choice(ctx, "unpushed_diff_policy", WorktreePolicy::HandoverOrEscalate, POLICIES);
    let prefix = section.text(ctx, "child_worktree_prefix", Some("ws-steal"), false).filter(|prefix| {
      let valid = prefix.len() <= MAX_PREFIX_LEN
        && prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
      if !valid {
        ctx.reject(
          ConfigErrorCode::InvalidFormat,
          section.path("child_worktree_prefix"),
          "must match [a-z0-9_-]{1,32}",
        );
      }
      valid
    });
    Some(Self { unpushed_diff_policy: policy?, child_worktree_prefix: prefix? })
  }
}

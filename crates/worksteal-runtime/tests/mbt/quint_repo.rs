//! Quint の `RepoConfig` レコード（比べる 3 項目と、割当の資格に使う `max_attempts`）。

use worksteal_domain::WorktreePolicy;

use crate::itf_value::ItfValue;
use crate::quint_tags::QuintTags;

/// リポジトリの設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuintRepo {
  /// 同時ワーカー数の上限。
  pub max_workers: u64,
  /// 一時停止。
  pub paused: bool,
  /// 未 push 差分の方針。
  pub policy: WorktreePolicy,
  /// 試行回数の上限（Quint の `isTaskExecutable`）。
  pub max_attempts: u64,
}

impl QuintRepo {
  /// レコードから読む。
  pub fn parse(value: &ItfValue) -> Result<Self, String> {
    Ok(Self {
      max_workers: value.field("max_workers")?.uint()?,
      paused: value.field("paused")?.bool()?,
      policy: QuintTags::policy(value.field("unpushed_diff_policy")?.unit_tag()?)?,
      max_attempts: value.field("max_attempts")?.uint()?,
    })
  }
}

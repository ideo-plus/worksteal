//! Quint の `Task` レコード。

use worksteal_domain::{PriorityTier, TaskState};

use crate::itf_value::ItfValue;
use crate::quint_tags::QuintTags;
use crate::quint_worktree::QuintWorktree;

/// Quint のリース（`worker`・`epoch`・活動時刻・`Idle` 観測時刻）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuintLease {
  /// 担当ワーカー。
  pub worker: u64,
  /// 世代。
  pub epoch: u64,
  /// 実効活動時刻。
  pub effective_activity_at: i128,
  /// `Idle`/`Completed` を観測した時刻。
  pub idle_observed_at: Option<i128>,
}

/// Quint のタスク（比べる項目と、ハーネスが入力を組むのに使う項目）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuintTask {
  /// キー。
  pub key: u64,
  /// リポジトリ。
  pub repo: u64,
  /// 紐付く Issue（昇順）。
  pub linked_issues: Vec<u64>,
  /// 親 Issue。
  pub parent_issue: Option<u64>,
  /// PR。
  pub pr_number: Option<u64>,
  /// 主状態。
  pub state: TaskState,
  /// 基底優先度。
  pub base_priority: PriorityTier,
  /// 上書き優先度。
  pub override_priority: Option<PriorityTier>,
  /// 回復 tier。
  pub recovery_tier: Option<PriorityTier>,
  /// ローカル除外。
  pub excluded_locally: bool,
  /// ラベル除外。
  pub excluded_by_label: bool,
  /// リース。
  pub active_lease: Option<QuintLease>,
  /// 最後の担当。
  pub last_worker: Option<u64>,
  /// 最後の世代。
  pub last_epoch: u64,
  /// 試行回数。
  pub attempts: u64,
  /// 冷却の期限。
  pub cooldown_until: i128,
  /// PR を作った時刻。
  pub pr_opened_at: Option<i128>,
  /// マージ時刻。
  pub merged_at: Option<i128>,
  /// 閉じ漏れを警告したか。
  pub issue_close_warned: bool,
  /// 作業ツリーの状態。
  pub worktree_state: QuintWorktree,
  /// 未 push 差分の安全 4 条件。
  pub unpushed_safe_4conds: bool,
  /// 観測の通し番号。
  pub last_obs_seq: i128,
  /// Webhook の最終観測時刻。
  pub last_webhook_observed_at: i128,
  /// エスカレーション理由（`EscNone` など列挙子名のまま）。
  pub escalated_reason: String,
}

impl QuintTask {
  /// レコードから読む。
  pub fn parse(value: &ItfValue) -> Result<Self, String> {
    let tag = |name: &str| value.field(name).and_then(ItfValue::unit_tag).map(str::to_string);
    let opt_int = |name: &str| value.field(name)?.option()?.map(ItfValue::int).transpose();
    let opt_tier =
      |name: &str| value.field(name)?.option()?.map(|tier| tier.unit_tag().and_then(QuintTags::priority)).transpose();
    Ok(Self {
      key: value.field("key")?.uint()?,
      repo: value.field("repo")?.uint()?,
      linked_issues: value.field("linked_issues")?.uint_set()?,
      parent_issue: opt_int("parent_issue")?.map(|n| u64::try_from(n).map_err(|e| e.to_string())).transpose()?,
      pr_number: opt_int("pr_number")?.map(|n| u64::try_from(n).map_err(|e| e.to_string())).transpose()?,
      state: QuintTags::task_state(&tag("state")?)?,
      base_priority: QuintTags::priority(&tag("base_priority")?)?,
      override_priority: opt_tier("override_priority")?,
      recovery_tier: opt_tier("recovery_tier")?,
      excluded_locally: value.field("excluded_locally")?.bool()?,
      excluded_by_label: value.field("excluded_by_label")?.bool()?,
      active_lease: value.field("active_lease")?.option()?.map(parse_lease).transpose()?,
      last_worker: opt_int("last_worker")?.map(|n| u64::try_from(n).map_err(|e| e.to_string())).transpose()?,
      last_epoch: value.field("last_epoch")?.uint()?,
      attempts: value.field("attempts")?.uint()?,
      cooldown_until: value.field("cooldown_until")?.int()?,
      pr_opened_at: opt_int("pr_opened_at")?,
      merged_at: opt_int("merged_at")?,
      issue_close_warned: value.field("issue_close_warned")?.bool()?,
      worktree_state: QuintWorktree::parse(&tag("worktree_state")?)?,
      unpushed_safe_4conds: value.field("unpushed_safe_4conds")?.bool()?,
      last_obs_seq: value.field("last_obs_seq")?.int()?,
      last_webhook_observed_at: value.field("last_webhook_observed_at")?.int()?,
      escalated_reason: tag("escalated_reason")?,
    })
  }

  /// Quint の `effectivePriority`。
  pub fn effective_priority(&self) -> PriorityTier {
    self.recovery_tier.or(self.override_priority).unwrap_or(self.base_priority)
  }
}

fn parse_lease(value: &ItfValue) -> Result<QuintLease, String> {
  Ok(QuintLease {
    worker: value.field("worker")?.uint()?,
    epoch: value.field("epoch")?.uint()?,
    effective_activity_at: value.field("effective_activity_at")?.int()?,
    idle_observed_at: value.field("idle_observed_at")?.option()?.map(ItfValue::int).transpose()?,
  })
}

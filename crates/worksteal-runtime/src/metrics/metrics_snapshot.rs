//! `/metrics` の 1 回分の数値（核とデーモンの計数を合わせたもの。文字列化は `prometheus_text` が行う）。

use std::collections::BTreeMap;

/// ラベル値は検証済み設定の `repo` と固定の列挙だけ（タスク ULID・番号・パス・エラー文は入れない）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricsSnapshot {
  /// `worksteal_active_workers{repo}`。
  pub active_workers: BTreeMap<String, u64>,
  /// `worksteal_queue_depth{repo,tier}`。
  pub queue_depth: BTreeMap<(String, &'static str), u64>,
  /// `worksteal_steals_total{repo,reason}`。
  pub steals: BTreeMap<(String, &'static str), u64>,
  /// `worksteal_stale_epoch_rejections_total{repo}`。
  pub stale_epoch_rejections: BTreeMap<String, u64>,
  /// `worksteal_escalations_total{repo,reason}`。
  pub escalations: BTreeMap<(String, &'static str), u64>,
  /// `worksteal_config_reload_failures_total`。
  pub config_reload_failures: u64,
  /// `worksteal_host_kern_num_files_permille`。
  pub host_kern_num_files_permille: u64,
  /// `worksteal_webhook_requests_total{result}`。
  pub webhook_requests: BTreeMap<&'static str, u64>,
  /// `worksteal_github_poll_failures_total{repo,kind}`。
  pub github_poll_failures: BTreeMap<(String, &'static str), u64>,
  /// `worksteal_github_rate_limit_remaining`（未観測なら出さない）。
  pub github_rate_limit_remaining: Option<u64>,
  /// `worksteal_start_gate_denials_total{repo,reason}`。
  pub start_gate_denials: BTreeMap<(String, &'static str), u64>,
  /// `worksteal_outbox_entries{status}`。
  pub outbox_entries: BTreeMap<&'static str, u64>,
  /// `worksteal_host_active_lean_builds`。
  pub host_active_lean_builds: u64,
  /// `worksteal_host_active_apalache_runs`。
  pub host_active_apalache_runs: u64,
  /// `worksteal_host_sample_failures_total{source}`。
  pub host_sample_failures: BTreeMap<&'static str, u64>,
}

impl MetricsSnapshot {
  /// `Steals` の理由の集合。
  pub const STEAL_REASONS: [&'static str; 4] = ["lease_expired", "fast_fail", "merge_queue_ejected", "stale_pr"];
  /// `Escalations` の理由の集合。
  pub const ESCALATION_REASONS: [&'static str; 4] =
    ["poison_pill", "restricted_action", "unpushed_diff_unsafe", "unclosed_issues_after_merge"];
  /// 優先度の段（`PriorityTier` の 4 値）。
  pub const TIERS: [&'static str; 4] = ["merge_queue_recovery", "stale_pr_recovery", "bug_first", "normal"];
  /// Webhook の受付結果。
  pub const WEBHOOK_RESULTS: [&'static str; 7] =
    ["accepted", "duplicate", "ignored", "bad_signature", "too_large", "bad_request", "busy"];
  /// GitHub の取得失敗の種類。
  pub const POLL_FAILURE_KINDS: [&'static str; 5] =
    ["unavailable", "rate_limited", "malformed", "rejected", "incomplete"];
  /// 起動前ゲートの拒否理由（`GateDenial` の 6 値）。
  pub const GATE_DENIALS: [&'static str; 6] =
    ["cooldown", "repo_limit", "global_limit", "min_gap", "reserved", "gate_failed"];
  /// Outbox の 6 状態。
  pub const OUTBOX_STATUSES: [&'static str; 6] =
    ["pending", "in_flight", "delivered", "failed_retry", "dead_letter", "superseded"];
  /// ホスト資源の観測元。
  pub const SAMPLE_SOURCES: [&'static str; 3] = ["sysctl", "heavy_queue", "lsof"];
}

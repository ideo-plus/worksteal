//! `MetricsSnapshot` を Prometheus のテキスト形式にする（系列は名前順）。

use std::collections::BTreeMap;

use super::{MetricFamily, MetricsSnapshot};

/// `/metrics` の応答の `Content-Type`。
pub const PROMETHEUS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// 全 15 系列（正本 7・提案 8）を名前順に描く。固定の列挙のラベルは値が 0 でも全部出す。
pub fn render_prometheus(snapshot: &MetricsSnapshot) -> String {
  let mut families = families(snapshot);
  families.sort_by_key(|family| family.name);
  let mut out = String::new();
  for family in &families {
    family.render_into(&mut out);
  }
  out
}

fn families(s: &MetricsSnapshot) -> Vec<MetricFamily> {
  vec![
    family("worksteal_active_workers", "Busy worker slots per repository.", "gauge", by_repo(&s.active_workers)),
    family("worksteal_queue_depth", "Queued tasks per repository and tier.", "gauge", by_pair(&s.queue_depth, "tier")),
    family("worksteal_steals_total", "Reassignments by cause.", "counter", by_pair(&s.steals, "reason")),
    family(
      "worksteal_stale_epoch_rejections_total",
      "Reports and pushes rejected for a stale epoch.",
      "counter",
      by_repo(&s.stale_epoch_rejections),
    ),
    family("worksteal_escalations_total", "Escalations by reason.", "counter", by_pair(&s.escalations, "reason")),
    family(
      "worksteal_config_reload_failures_total",
      "Rejected configuration reloads.",
      "counter",
      vec![(Vec::new(), s.config_reload_failures)],
    ),
    family(
      "worksteal_host_kern_num_files_permille",
      "kern.num_files per mille of kern.maxfiles.",
      "gauge",
      vec![(Vec::new(), s.host_kern_num_files_permille)],
    ),
    family(
      "worksteal_webhook_requests_total",
      "Webhook requests by result.",
      "counter",
      fixed(&s.webhook_requests, "result", &MetricsSnapshot::WEBHOOK_RESULTS),
    ),
    family(
      "worksteal_github_poll_failures_total",
      "GitHub polling failures by kind.",
      "counter",
      by_pair(&s.github_poll_failures, "kind"),
    ),
    family(
      "worksteal_github_rate_limit_remaining",
      "Smallest GitHub GraphQL rate limit remaining.",
      "gauge",
      s.github_rate_limit_remaining.map(|v| (Vec::new(), v)).into_iter().collect(),
    ),
    family(
      "worksteal_start_gate_denials_total",
      "Start gate denials by reason.",
      "counter",
      by_pair(&s.start_gate_denials, "reason"),
    ),
    family(
      "worksteal_outbox_entries",
      "Outbox rows by status.",
      "gauge",
      fixed(&s.outbox_entries, "status", &MetricsSnapshot::OUTBOX_STATUSES),
    ),
    family(
      "worksteal_host_active_lean_builds",
      "Running Lean builds in heavy-queue.",
      "gauge",
      vec![(Vec::new(), s.host_active_lean_builds)],
    ),
    family(
      "worksteal_host_active_apalache_runs",
      "Running Apalache runs in heavy-queue.",
      "gauge",
      vec![(Vec::new(), s.host_active_apalache_runs)],
    ),
    family(
      "worksteal_host_sample_failures_total",
      "Host resource sampling failures by source.",
      "counter",
      fixed(&s.host_sample_failures, "source", &MetricsSnapshot::SAMPLE_SOURCES),
    ),
  ]
}

type Samples = Vec<(Vec<(&'static str, String)>, u64)>;

const fn family(name: &'static str, help: &'static str, kind: &'static str, samples: Samples) -> MetricFamily {
  MetricFamily { name, help, kind, samples }
}

fn by_repo(values: &BTreeMap<String, u64>) -> Samples {
  values.iter().map(|(repo, value)| (vec![("repo", repo.clone())], *value)).collect()
}

fn by_pair(values: &BTreeMap<(String, &'static str), u64>, label: &'static str) -> Samples {
  values
    .iter()
    .map(|((repo, other), value)| (vec![("repo", repo.clone()), (label, (*other).to_string())], *value))
    .collect()
}

fn fixed(values: &BTreeMap<&'static str, u64>, label: &'static str, names: &[&'static str]) -> Samples {
  names.iter().map(|name| (vec![(label, (*name).to_string())], values.get(name).copied().unwrap_or(0))).collect()
}

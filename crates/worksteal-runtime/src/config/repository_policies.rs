//! `repositories[].heartbeat` と `repositories[].retry` をドメインのポリシー型へ変換する。

use worksteal_domain::{DurationSecs, HeartbeatPolicy, RetryLimit, RetryPolicy};

use super::ConfigErrorCode;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;

const HEARTBEAT_KEYS: &[&str] = &[
  "inactivity_timeout_sec",
  "grace_period_sec",
  "fast_fail_on_quota_429",
  "fast_fail_on_process_exit",
  "extend_on_worktree_process",
  "extend_on_heavy_queue",
];
const RETRY_KEYS: &[&str] = &["max_attempts", "backoff_secs"];
const DEFAULT_BACKOFF_SECS: &[u64] = &[30, 120, 300];

/// `heartbeat` 節を `HeartbeatPolicy` として読む。
pub(crate) fn read_heartbeat(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>) -> Option<HeartbeatPolicy> {
  let section = repo.section(ctx, "heartbeat", HEARTBEAT_KEYS);
  let inactivity = section.integer(ctx, "inactivity_timeout_sec", IntSpec { min: 60, max: 7200, default: Some(900) });
  let grace = section.integer(ctx, "grace_period_sec", IntSpec { min: 0, max: 1800, default: Some(120) });
  let quota = section.boolean(ctx, "fast_fail_on_quota_429", true);
  let exit = section.boolean(ctx, "fast_fail_on_process_exit", true);
  let worktree = section.boolean(ctx, "extend_on_worktree_process", true);
  let heavy = section.boolean(ctx, "extend_on_heavy_queue", true);
  Some(HeartbeatPolicy {
    inactivity_timeout_sec: DurationSecs::new(inactivity?),
    grace_period_sec: DurationSecs::new(grace?),
    fast_fail_on_quota_429: quota?,
    fast_fail_on_process_exit: exit?,
    extend_on_worktree_process: worktree?,
    extend_on_heavy_queue: heavy?,
  })
}

/// `retry` 節を `RetryPolicy` として読む（長さ不足・減少列は `Inconsistent`）。
pub(crate) fn read_retry(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>) -> Option<RetryPolicy> {
  let section = repo.section(ctx, "retry", RETRY_KEYS);
  let max_attempts = section.integer(ctx, "max_attempts", IntSpec { min: 1, max: 10, default: Some(3) });
  let element = IntSpec { min: 1, max: 86_400, default: None };
  let backoff = section.integer_list(ctx, "backoff_secs", DEFAULT_BACKOFF_SECS, element);
  let (max_attempts, backoff) = (max_attempts?, backoff?);
  let path = section.path("backoff_secs");
  let mut consistent = true;
  let required = usize::try_from(max_attempts.saturating_sub(1)).ok()?;
  if backoff.len() < required {
    consistent = false;
    let message =
      format!("backoff_secs has {} element(s); max_attempts {max_attempts} needs at least {required}", backoff.len());
    ctx.reject(ConfigErrorCode::Inconsistent, path.clone(), message);
  }
  for (i, pair) in backoff.windows(2).enumerate() {
    if pair[1] < pair[0] {
      consistent = false;
      let message = format!("backoff_secs must be non-decreasing ({} < {})", pair[1], pair[0]);
      ctx.reject(ConfigErrorCode::Inconsistent, path.index(i + 1), message);
    }
  }
  if !consistent {
    return None;
  }
  let limit = RetryLimit::new(u8::try_from(max_attempts).ok()?).ok()?;
  let steps = backoff.into_iter().map(DurationSecs::new).collect();
  RetryPolicy::new(limit, steps).ok()
}

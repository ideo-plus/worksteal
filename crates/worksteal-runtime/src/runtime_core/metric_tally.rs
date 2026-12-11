//! 核が数えるリポジトリ別の計数（`/metrics` の counter。再起動で 0 に戻る）。

use std::collections::BTreeMap;

use worksteal_domain::{DomainEvent, EscalationReason, OrcaWorkerStatus, PriorityTier};

use crate::{GateDenial, KeyInternTable, OrcaStatusSample, RepoId, WorkerId};

/// 計数の系列。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Series {
  Steal,
  StaleEpoch,
  Escalation,
  GateDenial,
}

/// `(系列, repo, 理由)` ごとの計数。理由は固定の列挙だけ。
#[derive(Debug, Clone, Default)]
pub(crate) struct MetricTally {
  counts: BTreeMap<(Series, RepoId, &'static str), u64>,
}

impl MetricTally {
  pub(crate) fn bump(&mut self, series: Series, repo: &RepoId, reason: &'static str) {
    let slot = self.counts.entry((series, repo.clone(), reason)).or_insert(0);
    *slot = slot.saturating_add(1);
  }

  /// 系列の計数を `(repo, 理由) → 値` で返す。
  pub(crate) fn series(&self, series: Series) -> impl Iterator<Item = (&RepoId, &'static str, u64)> {
    self
      .counts
      .iter()
      .filter(move |((s, ..), _)| *s == series)
      .map(|((_, repo, reason), value)| (repo, *reason, *value))
  }

  /// 確定したイベントから盗み（再割当の原因）とエスカレーションを数える。`WorkerFaulted` は、そのワーカーの直近の
  /// 標本がプロセス終了（`Completed`・`Errored`）なら `fast_fail`、それ以外（無活動の失効）は `lease_expired`。
  pub(crate) fn absorb_events(
    &mut self,
    repo: &RepoId,
    events: &[DomainEvent],
    interns: &KeyInternTable,
    sample_of: impl Fn(&WorkerId) -> Option<OrcaStatusSample>,
  ) {
    for event in events {
      let counted = match event {
        | DomainEvent::WorkerFaulted { worker_key, .. } => {
          let exited = interns.worker_id(*worker_key).and_then(&sample_of).is_some_and(|sample| {
            matches!(sample, OrcaStatusSample::Known(OrcaWorkerStatus::Completed | OrcaWorkerStatus::Errored))
          });
          Some((Series::Steal, if exited { "fast_fail" } else { "lease_expired" }))
        },
        | DomainEvent::MergeQueueEjected { .. } => Some((Series::Steal, "merge_queue_ejected")),
        | DomainEvent::TaskPriorityUpdated { priority: PriorityTier::StalePrRecovery, .. } => {
          Some((Series::Steal, "stale_pr"))
        },
        | DomainEvent::TaskEscalated { reason, .. } => Some((Series::Escalation, escalation_reason(*reason))),
        | _ => None,
      };
      if let Some((series, reason)) = counted {
        self.bump(series, repo, reason);
      }
    }
  }
}

/// `worksteal_escalations_total` の `reason`。
pub(crate) const fn escalation_reason(reason: EscalationReason) -> &'static str {
  match reason {
    | EscalationReason::PoisonPill { .. } => "poison_pill",
    | EscalationReason::RestrictedAction(_) => "restricted_action",
    | EscalationReason::UnpushedDiffUnsafe => "unpushed_diff_unsafe",
    | EscalationReason::UnclosedIssuesAfterMerge => "unclosed_issues_after_merge",
  }
}

/// `worksteal_start_gate_denials_total` の `reason`。
pub(crate) const fn gate_denial_reason(denial: GateDenial) -> &'static str {
  match denial {
    | GateDenial::Cooldown => "cooldown",
    | GateDenial::RepoLimit => "repo_limit",
    | GateDenial::GlobalLimit => "global_limit",
    | GateDenial::MinGap => "min_gap",
    | GateDenial::Reserved => "reserved",
    | GateDenial::GateFailed => "gate_failed",
  }
}

/// `worksteal_queue_depth` の `tier`。
pub(crate) const fn tier_name(tier: PriorityTier) -> &'static str {
  match tier {
    | PriorityTier::MergeQueueRecovery => "merge_queue_recovery",
    | PriorityTier::StalePrRecovery => "stale_pr_recovery",
    | PriorityTier::BugFirst => "bug_first",
    | PriorityTier::Normal => "normal",
  }
}

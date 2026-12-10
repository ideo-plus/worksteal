//! 時刻の進行と割当のコマンド。

use worksteal_domain::DurationSecs;

use crate::WorkerId;

/// 1 プールの時刻系遷移と割当。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickCommand {
  /// `tick_cooldown`。
  TickCooldown,
  /// `promote_stale_prs`。
  PromoteStalePrs {
    /// `stale_pr_threshold_sec`。
    threshold: DurationSecs,
  },
  /// `schedule_next`。
  ScheduleNext {
    /// 割り当てるワーカー。
    worker: WorkerId,
  },
  /// `steal_task`。
  Steal {
    /// 盗むワーカー。
    worker: WorkerId,
  },
  /// `schedule_and_steal`。
  ScheduleAndSteal,
}

//! タイマーの入力。

/// 周期処理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerInput {
  /// 全プールで `tick_cooldown`。
  CooldownSweep,
  /// 全プールで `promote_stale_prs`。
  StalePrSweep,
  /// `AwaitingIssueClose` の各タスクの Issue を取り直す（`FetchTaskSnapshot`）。
  IssueCloseSweep,
  /// 割当の 1 巡（ゲート対象は起動前判定、それ以外は空きスロットごとの 1 本割当）。
  ScheduleRound,
  /// 再試行の時刻が来た Outbox 行を配送する（配送は毎入力の後にも試みる）。
  OutboxDue,
  /// 保持期限を過ぎた Webhook の処理済み記録と監査行を刈り込み、WAL をチェックポイントする。
  Maintenance,
}

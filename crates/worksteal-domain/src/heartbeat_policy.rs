//! リポジトリ単位の複合ハートビート評価ポリシー。

use crate::DurationSecs;

/// 複合ハートビートのタイムアウト・猶予・fast-fail・リース延長設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeartbeatPolicy {
  /// 外部プロセスなしの無活動タイムアウト秒数（既定 900 秒）。
  pub inactivity_timeout_sec: DurationSecs,
  /// 猶予期間秒数（既定 120 秒）。
  pub grace_period_sec: DurationSecs,
  /// クォータ上限（`QuotaPaused` / 429）で即時 `Faulted` にする設定。
  pub fast_fail_on_quota_429: bool,
  /// プロセス異常終了（`Errored`）で即時 `Faulted` にする設定。
  pub fast_fail_on_process_exit: bool,
  /// 作業ツリー内プロセス観測時にリースを延長する設定。
  pub extend_on_worktree_process: bool,
  /// `heavy-queue` 実行観測時にリースを延長する設定。
  pub extend_on_heavy_queue: bool,
}

impl HeartbeatPolicy {
  /// 設計仕様の既定値（無活動 900 秒・猶予 120 秒・全フラグ有効）を返す。
  pub const fn default_policy() -> Self {
    Self {
      inactivity_timeout_sec: DurationSecs::new(900),
      grace_period_sec: DurationSecs::new(120),
      fast_fail_on_quota_429: true,
      fast_fail_on_process_exit: true,
      extend_on_worktree_process: true,
      extend_on_heavy_queue: true,
    }
  }

  /// 無活動タイムアウトと猶予期間の合計秒数を飽和加算で返す。
  pub const fn total_inactivity_limit(&self) -> DurationSecs {
    self.inactivity_timeout_sec.saturating_add(self.grace_period_sec)
  }
}

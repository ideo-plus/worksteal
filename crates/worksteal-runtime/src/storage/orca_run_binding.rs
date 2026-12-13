//! 起動時の Orca の Run の照合（REV46-006・REV31-003・Issue #73）。配送の冪等印（`ws-idem:`）は Run の中でしか
//! 探せないので、未完了の起動命令や停止を残したまま Run が替わると、同じワーカーを二重に起動しうる。Run の自動の記録は
//! 最初の起動だけにし、以後の切り替えは運用者の明示の受け入れ（`acknowledge-orca-run`）に限る。時間では切り替えない。

/// `scheduler_meta.orca_run_id` と `orca run-current` の照合の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrcaRunBinding {
  /// 記録済みの Run と同じ（何も書かない）。
  Unchanged,
  /// 未記録の DB で、配送を始めた未完了の起動命令がないので、今の Run を記録した（初回起動）。
  Recorded,
  /// 記録済みの Run と違う（未完了の配送の有無を問わない）、または未記録で配送を始めた未完了の起動命令
  /// （`in_flight`・`failed_retry`）が残っている。起動を止める（終了コード 3）。
  /// 回復はデーモンを止めて `worksteal acknowledge-orca-run` で行う。
  Refused,
}

impl OrcaRunBinding {
  /// 記録済みの Run・今の Run・未完了の起動命令の数から決める。未記録で未完了の起動命令がある DB は、どの Run で
  /// 配送したか分からないので、Run が違う場合と同じく止める。
  pub fn decide(stored: Option<&str>, current: &str, open_launches: u64) -> Self {
    match stored {
      | Some(stored) if stored == current => Self::Unchanged,
      | None if open_launches == 0 => Self::Recorded,
      | _ => Self::Refused,
    }
  }

  /// 起動を続けてよいか。
  pub const fn admits(self) -> bool {
    !matches!(self, Self::Refused)
  }
}

#[cfg(test)]
mod tests {
  use super::OrcaRunBinding;

  #[test]
  fn only_the_first_run_is_recorded_automatically() {
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r1", 3), OrcaRunBinding::Unchanged);
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r1", 0), OrcaRunBinding::Unchanged);
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r2", 0), OrcaRunBinding::Refused);
    assert_eq!(OrcaRunBinding::decide(None, "r2", 0), OrcaRunBinding::Recorded);
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r2", 1), OrcaRunBinding::Refused);
    assert_eq!(OrcaRunBinding::decide(None, "r2", 1), OrcaRunBinding::Refused);
    assert!(OrcaRunBinding::Recorded.admits() && OrcaRunBinding::Unchanged.admits());
    assert!(!OrcaRunBinding::Refused.admits());
  }
}

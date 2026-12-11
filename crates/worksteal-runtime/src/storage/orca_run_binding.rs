//! 起動時の Orca の Run の照合（REV46-006）。配送の冪等印（`ws-idem:`）は Run の中でしか探せないので、未完了の
//! 起動命令を残したまま Run が替わると、同じワーカーを二重に起動しうる。その窓を起動時に閉じる。

/// `scheduler_meta.orca_run_id` と `orca run-current` の照合の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrcaRunBinding {
  /// 記録済みの Run と同じ（何も書かない）。
  Unchanged,
  /// 未完了の起動命令がないので、今の Run を記録した（初回起動・Run の切り替え）。
  Recorded,
  /// Run が違い（または未記録で）、配送を始めた未完了の起動命令（`in_flight`・`failed_retry`）が残っている。
  /// 起動を止める（終了コード 3）。一度も配送していない `pending` は前の Run に冪等印が無いので数えない（REV47-001）。
  /// 回復はデーモンを止めて `worksteal acknowledge-orca-run` で行う。
  Refused,
}

impl OrcaRunBinding {
  /// 記録済みの Run・今の Run・未完了の起動命令の数から決める。未記録で未完了の起動命令がある DB は、どの Run で
  /// 配送したか分からないので、Run が違う場合と同じく止める。
  pub fn decide(stored: Option<&str>, current: &str, open_launches: u64) -> Self {
    if stored == Some(current) {
      Self::Unchanged
    } else if open_launches == 0 {
      Self::Recorded
    } else {
      Self::Refused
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
  fn a_changed_run_is_refused_only_while_launches_are_open() {
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r1", 3), OrcaRunBinding::Unchanged);
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r1", 0), OrcaRunBinding::Unchanged);
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r2", 0), OrcaRunBinding::Recorded);
    assert_eq!(OrcaRunBinding::decide(None, "r2", 0), OrcaRunBinding::Recorded);
    assert_eq!(OrcaRunBinding::decide(Some("r1"), "r2", 1), OrcaRunBinding::Refused);
    assert_eq!(OrcaRunBinding::decide(None, "r2", 1), OrcaRunBinding::Refused);
    assert!(OrcaRunBinding::Recorded.admits() && OrcaRunBinding::Unchanged.admits());
    assert!(!OrcaRunBinding::Refused.admits());
  }
}

//! 担当 Orca Bot への連絡の本文。

use worksteal_domain::{EscalationReason, FencingEpoch, IssueNumber, PrNumber};

use super::{ReportedViolation, WorktreeDisclosure};
use crate::{ConfigHash, ConfigViolation, IdempotencyKey, TaskUlid, WorkerId};

/// 担当 Orca Bot への連絡の本文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LieutenantNotice {
  /// エスカレーション（ポイズンピル・禁止操作・未 push 差分・閉じ漏れ）。
  Escalated {
    /// 対象タスク。
    task: TaskUlid,
    /// 理由。
    reason: EscalationReason,
    /// 関係する PR。
    pr: Option<PrNumber>,
    /// 閉じていない Issue。
    unclosed_issues: Vec<IssueNumber>,
    /// `UnpushedDiffUnsafe` の元の作業ツリー（不明・他の理由は `None`）。
    worktree: Option<WorktreeDisclosure>,
  },
  /// 前の担当があるタスクの再割当。
  Handover {
    /// 対象タスク。
    task: TaskUlid,
    /// 前の担当。
    old_worker: WorkerId,
    /// 前の担当のエポック。
    stale_epoch: FencingEpoch,
    /// 新しい担当。
    new_worker: WorkerId,
    /// 新しい担当のエポック。
    new_epoch: FencingEpoch,
  },
  /// 設定の再読込に失敗した。
  ReloadFailed {
    /// 読もうとした設定のハッシュ（読めなかった場合は `None`）。
    attempted_hash: Option<ConfigHash>,
    /// 有効なまま残る設定のハッシュ。
    active_hash: ConfigHash,
    /// 違反（最大 `MAX_REPORTED_VIOLATIONS` 件）。
    violations: Vec<ReportedViolation>,
  },
  /// 旧担当の停止を確認できず、`worker-show` による終了確認監視へ切り替えた（`stop_unknown`）。
  StopUnconfirmed { task: TaskUlid, dispatch: crate::DispatchId },
  /// 特定した旧担当への `worker-stop` が失敗したため停止を再試行している（`LOCATED_STOP_FAILED`）。
  StopRetryPending { task: TaskUlid, dispatch: crate::DispatchId },
  /// 起動・引き継ぎ・停止の照合で不在または担当を確定できず保留した（原因ごとに 1 回通知）。
  LookupHeld {
    /// 保留している配送行の冪等キー。
    held_key: IdempotencyKey,
    /// 対象タスク（分かる場合）。
    task: Option<TaskUlid>,
    /// 停止の照合か（`false` なら起動・引き継ぎの照合）。
    stop: bool,
    /// 保留の原因。
    cause: super::LookupCause,
  },
  /// Outbox の行の配送をあきらめた（`DeadLetter`）。`Notice` の行があきらめられても新しい通知は作らない。
  DeliveryAbandoned {
    /// あきらめた行の冪等キー。
    abandoned_key: IdempotencyKey,
    /// 関係するタスク。
    task: Option<TaskUlid>,
    /// 最後の失敗の内容。
    detail: String,
  },
  /// タスクの取り直しが `Malformed`（Issue や PR を引けない）で上限まで続いたので、自動の取り直しを止めた。
  SnapshotUnavailable {
    /// 対象タスク。
    task: TaskUlid,
    /// 続けて失敗した回数。
    failures: u32,
    /// 最後の失敗の内容。
    detail: String,
  },
}

impl LieutenantNotice {
  /// 元の作業ツリーを開示する通知なら、その開示（生成時の経路つき）。
  pub const fn disclosure(&self) -> Option<&WorktreeDisclosure> {
    match self {
      | Self::Escalated { worktree: Some(disclosure), .. } => Some(disclosure),
      | _ => None,
    }
  }

  /// `ReloadFailed` に載せる違反の最大件数。
  pub const MAX_REPORTED_VIOLATIONS: usize = 50;

  /// 再読込失敗の連絡を作る。違反は先頭から `MAX_REPORTED_VIOLATIONS` 件で切る。
  pub fn reload_failed(
    attempted_hash: Option<ConfigHash>,
    active_hash: ConfigHash,
    violations: &[ConfigViolation],
  ) -> Self {
    let violations =
      violations.iter().take(Self::MAX_REPORTED_VIOLATIONS).map(ReportedViolation::from_violation).collect();
    Self::ReloadFailed { attempted_hash, active_hash, violations }
  }
}

#[cfg(test)]
mod tests {
  use super::LieutenantNotice;
  use crate::{ConfigErrorCode, ConfigHash, ConfigViolation, FieldPath};

  #[test]
  fn reload_failed_keeps_at_most_fifty_violations() {
    let violation = ConfigViolation::new(ConfigErrorCode::Syntax, FieldPath::root().key("x"), "broken");
    let violations = vec![violation; 60];
    let active = ConfigHash::of_entries(&[]);
    let LieutenantNotice::ReloadFailed { violations, attempted_hash, .. } =
      LieutenantNotice::reload_failed(None, active, &violations)
    else {
      panic!("reload failed notice");
    };
    assert_eq!(attempted_hash, None);
    assert_eq!(violations.len(), LieutenantNotice::MAX_REPORTED_VIOLATIONS);
    assert!(violations.iter().all(|v| v.code == ConfigErrorCode::Syntax && v.message == "broken"));
  }
}

//! タイマーの周期処理（冷却の解除・古い PR の昇格・Issue の閉じ確認の取り直し）。

use worksteal_domain::{TaskState, TimestampSecs};

use super::{CommitSink, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::{GatewayCommand, TaskSnapshotRequest, TaskUlid, TickCommand};

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn sweep_cooldown(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    for repo in self.configured_repos() {
      let command = GatewayCommand::Tick { repo, command: TickCommand::TickCooldown };
      self.apply_command(command, now, out);
    }
  }

  pub(super) fn sweep_stale_prs(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    for repo in self.configured_repos() {
      let Some(threshold) = self.settings(&repo).map(|settings| settings.stale_pr_threshold_sec) else { continue };
      let command = GatewayCommand::Tick { repo, command: TickCommand::PromoteStalePrs { threshold } };
      self.apply_command(command, now, out);
    }
  }

  /// `AwaitingIssueClose` のタスクの Issue を取り直す。閉じ確認は取り直した結果（`TaskSnapshotFetched`）で行う。
  /// 取り直しの `Malformed` が上限まで続いたタスクは外す（担当 Orca Bot へ知らせ済み。手動の完了は Q16）。
  pub(super) fn sweep_issue_closures(&mut self, out: &mut RuntimeOutputs) {
    for repo in self.configured_repos() {
      let Some(pool) = self.pool(&repo) else { continue };
      for task in pool.tasks.iter().filter(|task| task.state == TaskState::AwaitingIssueClose) {
        let ulid = TaskUlid::from_key(task.key);
        if self.fetch_given_up(&repo, &ulid) {
          continue;
        }
        let request =
          TaskSnapshotRequest { repo: repo.clone(), issues: task.linked_issues.clone(), pr: task.pr_number };
        Self::request(out, PortRequest::FetchTaskSnapshot { task: Some(ulid), request });
      }
    }
  }
}

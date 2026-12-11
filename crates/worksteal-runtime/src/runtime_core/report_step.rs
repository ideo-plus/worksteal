//! ワーカーからのフェンシング付き報告。世代 `0` と旧世代は拒否して数える。

use serde_json::json;
use worksteal_domain::{DomainError, FencingEpoch, TimestampSecs, verify_fencing};

use super::commit_flow::rejection_audit;
use super::metric_tally::Series;
use super::{CommitSink, ControlReply, ReportControl, RuntimeCore, RuntimeOutputs};
use crate::{CommitBatch, FencedReport, GatewayCommand, GatewayError, RepoId, TaskCommand, TaskUlid};

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn on_report(&mut self, control: ReportControl, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match control {
      | ReportControl::ReportStatus { repo, task, epoch, pr } => {
        let Some(epoch) = self.fenced(&repo, &task, epoch, now, out) else { return };
        let command = match pr {
          | Some(pr) => GatewayCommand::task(repo, TaskCommand::LinkPr { task: task.to_key(), pr }),
          | None => GatewayCommand::Fenced { repo, report: FencedReport::UpdateStatus { task: task.to_key(), epoch } },
        };
        self.accept_with_reply(command, now, out);
      },
      | ReportControl::ReportComplete { repo, task, epoch, closed_issues } => {
        let Some(epoch) = self.fenced(&repo, &task, epoch, now, out) else { return };
        let report = FencedReport::Complete { task: task.to_key(), epoch, closed_issues };
        self.accept_with_reply(GatewayCommand::Fenced { repo, report }, now, out);
      },
      | ReportControl::VerifyEpoch { repo, task, epoch } => {
        if self.fenced(&repo, &task, epoch, now, out).is_some() {
          out.replies.push(ControlReply::EpochValid);
        }
      },
    }
  }

  /// 報告の世代を検証する。`0`・旧世代・未知のタスクは `StaleEpoch` として拒否し、監査と計数を残す。
  fn fenced(
    &mut self,
    repo: &RepoId,
    task: &TaskUlid,
    raw: u64,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Option<FencingEpoch> {
    let verdict = FencingEpoch::new(raw).map_err(|_| DomainError::StaleEpoch).and_then(|epoch| {
      let pool = self.pool(repo).ok_or(DomainError::RepoNotFound)?;
      verify_fencing(pool, task.to_key(), epoch).map(|()| epoch)
    });
    match verdict {
      | Ok(epoch) => Some(epoch),
      | Err(error) => {
        if error == DomainError::StaleEpoch {
          self.counters.stale_epoch_rejections = self.counters.stale_epoch_rejections.saturating_add(1);
          if self.settings(repo).is_some() {
            self.tally.bump(Series::StaleEpoch, repo, "stale_epoch");
          }
        }
        let error = GatewayError::Rejected(error);
        let mut audit = rejection_audit(Some(repo), Some(task), &error);
        // 監査の `epoch` 列は符号付き整数なので、入らない値は要約に文字列で残す（拒否を `fatal` にしない）。
        if i64::try_from(raw).is_ok() {
          audit.epoch = Some(raw);
        } else {
          audit.summary = json!({ "error": error.to_string(), "epoch": raw.to_string() });
        }
        self.record_side(CommitBatch { audits: vec![audit], ..CommitBatch::default() }, now, out);
        out.replies.push(ControlReply::Rejected(error));
        None
      },
    }
  }
}

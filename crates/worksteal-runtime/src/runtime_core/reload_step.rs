//! 原子的な設定の再読込（SC-025・SC-036・REV28-007・REV28-014）。
//!
//! 現行設定の複製に `try_reload` を適用し、プールの変更をまとめて準備し（全部成功か全部失敗）、`config_hash` と
//! 一緒に 1 トランザクションで永続化してから、メモリの状態と設定を差し替える。失敗したらドメインの表は変えず、
//! 計数・監査行・`ReloadFailed` 通知の Outbox 行だけを残す（Q-3c-1）。

use serde_json::json;
use worksteal_domain::{DomainError, TimestampSecs};

use super::outbox_rendering::notice;
use super::pool_reconciliation::reconcile_commands;
use super::{CommitSink, ConfigInput, ControlReply, EnvSnapshot, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::outbox::reload_failed_key;
use crate::storage::RELOAD_REJECTED_EVENT;
use crate::{
  AuditRecord, CommitBatch, ConfigErrorCode, ConfigHash, ConfigViolation, FieldPath, GatewayError, LieutenantNotice,
  OutboxPayload, OutboxRecord, RepoId, ReportedViolation,
};

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn on_config(&mut self, input: ConfigInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | ConfigInput::ReloadRequested => Self::request(out, PortRequest::ReadConfig),
      | ConfigInput::ConfigRead { bytes, env } => self.reload(&bytes, &env, now, out),
      | ConfigInput::ConfigReadFailed { violation } => self.reject_reload(None, vec![violation], now, out),
    }
  }

  fn reload(&mut self, bytes: &[u8], env: &EnvSnapshot, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let mut staged = self.config.clone();
    let busy = |repo: &str| self.busy_count_by_name(repo);
    let plan = match staged.try_reload(bytes, env, busy) {
      | Ok(plan) => plan,
      | Err(report) => {
        self.reject_reload(None, report.violations().to_vec(), now, out);
        return;
      },
    };
    let changed = plan.hot_reload().iter().map(ToString::to_string).collect();
    let attempted = staged.current().config_hash();
    let prepared = reconcile_commands(&self.gateway, staged.current())
      .and_then(|commands| self.gateway.prepare_batch(commands, now));
    let step = match prepared {
      | Ok(step) => step,
      | Err(error) => {
        self.reject_reload(Some(attempted), vec![gateway_violation(&error)], now, out);
        return;
      },
    };
    let batch = CommitBatch { config_hash: Some(attempted), ..CommitBatch::default() };
    if self.commit_step(step, batch, out).is_some() {
      if attempted != self.config.current().config_hash() {
        self.preparing_launch = None;
      }
      self.config = staged;
      self.prune_gates(now);
      out.replies.push(ControlReply::Reloaded(attempted, changed));
    }
  }

  /// REV28-014：リポジトリ名 → `RepoId` → `RepoKey` → 現行の `Busy` 数（未知なら 0）。
  fn busy_count_by_name(&self, repo: &str) -> u16 {
    RepoId::parse(repo)
      .ok()
      .and_then(|id| self.pool(&id))
      .map_or(0, |pool| u16::try_from(pool.busy_count()).unwrap_or(u16::MAX))
  }

  /// 失敗：計数し、監査行と `ReloadFailed` 通知を 1 つの小さなトランザクションで書き、違反を返す。
  fn reject_reload(
    &mut self,
    attempted: Option<ConfigHash>,
    violations: Vec<ConfigViolation>,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    self.counters.config_reload_failures = self.counters.config_reload_failures.saturating_add(1);
    self.reload_failures = self.reload_failures.saturating_add(1);
    let active = self.config.current().config_hash();
    let body = LieutenantNotice::reload_failed(attempted, active, &violations);
    let LieutenantNotice::ReloadFailed { violations: reported, .. } = &body else { return };
    let reported: Vec<ReportedViolation> = reported.clone();
    let audit = AuditRecord {
      event_type: RELOAD_REJECTED_EVENT,
      repo: None,
      task: None,
      epoch: None,
      summary: json!({
        "attempt": self.reload_failures,
        "active_hash": active.to_hex(),
        "violations": reported.iter().map(|v| json!({ "code": v.code.as_str(), "path": v.path.as_str() })).collect::<Vec<_>>(),
      }),
    };
    let mut batch = CommitBatch { audits: vec![audit], ..CommitBatch::default() };
    batch.outbox.extend(self.reload_failed_row(active, body));
    self.record_side(batch, now, out);
    out.replies.push(ControlReply::ReloadRejected(reported));
  }

  /// 通知は現行設定の最初のリポジトリの担当 Orca Bot へ送る（再読込は特定のリポジトリに属さない）。
  fn reload_failed_row(&self, active: ConfigHash, body: LieutenantNotice) -> Option<OutboxRecord> {
    let settings = self.config.current().repositories().first()?;
    let repo = RepoId::parse(&settings.repo).ok()?;
    let key = reload_failed_key(&active, self.reload_failures).ok()?;
    let message = notice(&key, &repo, settings, body);
    Some(OutboxRecord::pending(key, repo, OutboxPayload::Notice(message)))
  }
}

/// プールの変更をドメインが拒否した理由を設定の違反として表す（`ReloadPlan` の検査と同じ条件の二重確認）。
fn gateway_violation(error: &GatewayError) -> ConfigViolation {
  let code = match error {
    | GatewayError::Rejected(DomainError::MaxWorkersShrinkBelowBusy) => ConfigErrorCode::ShrinkBelowBusy,
    | GatewayError::Rejected(DomainError::RepoHasBusyWorkers) => ConfigErrorCode::RepoRemovalBusy,
    | _ => ConfigErrorCode::Inconsistent,
  };
  ConfigViolation::new(code, FieldPath::root().key("repositories"), error.to_string())
}

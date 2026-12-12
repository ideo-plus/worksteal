//! 外部判定の待ち（起動前ゲートと作業ツリー検査）。1 回の割当でだけ消費する。

use std::collections::BTreeMap;

use worksteal_domain::TimestampSecs;

use crate::{DispatchRecord, RepoId, TaskUlid, WorkerId, WorktreeInspection, WorktreePath};

/// 作業ツリー検査の状態。どちらも核の時刻を持ち、`2 * tick_interval_sec` を過ぎたら捨てる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InspectionSlot {
  /// 検査を要求した。
  Requested {
    seq: u64,
    prior: DispatchRecord,
    /// 要求した時刻。
    at: TimestampSecs,
  },
  /// 割当直前の再検査を要求した。
  Confirming { seq: u64, at: TimestampSecs, worker: WorkerId, prior: DispatchRecord },
  /// 結果が来た（次にそのタスクを割り当てるときに消費する）。
  Done {
    prior: DispatchRecord,
    /// 検査した時刻（`inspected_at`）。
    at: TimestampSecs,
    /// 検査結果。
    inspection: WorktreeInspection,
  },
}

impl InspectionSlot {
  pub(super) const fn prior(&self) -> &DispatchRecord {
    match self {
      | Self::Requested { prior, .. } | Self::Confirming { prior, .. } | Self::Done { prior, .. } => prior,
    }
  }

  pub(super) const fn at(&self) -> TimestampSecs {
    match self {
      | Self::Requested { at, .. } | Self::Confirming { at, .. } | Self::Done { at, .. } => *at,
    }
  }
}

/// 再検査した引き継ぎ候補。この候補専用の再許可にだけ結び付ける。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecheckedHandover {
  pub(crate) at: TimestampSecs,
  pub(crate) worker: WorkerId,
  pub(crate) prior: DispatchRecord,
  pub(crate) inspection: WorktreeInspection,
}

/// 問い合わせ中のゲート。通し番号で、遅れて届いた古い問い合わせの判定を区別する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GateInquiry {
  pub(crate) seq: u64,
  pub(crate) handover: Option<RecheckedHandover>,
  pub(crate) at: TimestampSecs,
}

/// ゲートの問い合わせ中のプールと、タスクごとの作業ツリー検査。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PendingAssignments {
  gates: BTreeMap<RepoId, GateInquiry>,
  next_gate_seq: u64,
  next_inspection_seq: u64,
  inspections: BTreeMap<(RepoId, TaskUlid), InspectionSlot>,
}

impl PendingAssignments {
  /// どこかのプールでゲートを問い合わせ中か（ゲートの間隔は全体なので、問い合わせは全体で 1 本にする）。
  pub(crate) fn any_gate(&self) -> bool {
    !self.gates.is_empty()
  }

  /// 新しい問い合わせを登録し、その通し番号を返す。
  pub(crate) fn request_gate(&mut self, repo: &RepoId, now: TimestampSecs, handover: Option<RecheckedHandover>) -> u64 {
    self.next_gate_seq = self.next_gate_seq.saturating_add(1);
    self.gates.insert(repo.clone(), GateInquiry { seq: self.next_gate_seq, at: now, handover });
    self.next_gate_seq
  }

  /// 通し番号が一致する問い合わせだけを取り出す（古い問い合わせへの判定では今の問い合わせを消さない）。
  pub(crate) fn take_gate(&mut self, repo: &RepoId, seq: u64) -> Option<GateInquiry> {
    self.gates.get(repo).filter(|inquiry| inquiry.seq == seq)?;
    self.gates.remove(repo)
  }

  /// 条件を満たす問い合わせだけを残す。
  pub(crate) fn retain_gates(&mut self, mut keep: impl FnMut(&RepoId, &GateInquiry) -> bool) {
    self.gates.retain(|repo, inquiry| keep(repo, inquiry));
  }

  /// 対象タスクの検査状態を取り出す。
  pub(crate) fn take_inspection(&mut self, repo: &RepoId, task: &TaskUlid) -> Option<InspectionSlot> {
    self.inspections.remove(&(repo.clone(), task.clone()))
  }

  pub(crate) fn inspection_seq(&mut self) -> Option<u64> {
    self.next_inspection_seq = self.next_inspection_seq.checked_add(1)?;
    Some(self.next_inspection_seq)
  }

  pub(crate) fn matches_inspection(&self, repo: &RepoId, task: &TaskUlid, seq: u64, worktree: &WorktreePath) -> bool {
    match self.inspections.get(&(repo.clone(), task.clone())) {
      | Some(
        InspectionSlot::Requested { seq: expected, prior, .. }
        | InspectionSlot::Confirming { seq: expected, prior, .. },
      ) => *expected == seq && prior.worktree.as_ref() == Some(worktree),
      | _ => false,
    }
  }

  pub(crate) fn set_inspection(&mut self, repo: &RepoId, task: &TaskUlid, slot: InspectionSlot) {
    self.inspections.insert((repo.clone(), task.clone()), slot);
  }

  /// 消費されないまま期限を過ぎた検査を捨てる。
  pub(crate) fn drop_stale_inspections(&mut self, fresh_since: u64) {
    self.inspections.retain(|_, slot| slot.at().get() >= fresh_since);
  }
}

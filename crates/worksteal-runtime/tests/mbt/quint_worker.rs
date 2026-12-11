//! Quint の `Worker` レコード。

use worksteal_domain::WorkerSlotState;

use crate::itf_value::ItfValue;
use crate::quint_tags::QuintTags;

/// Quint のワーカー。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuintWorker {
  /// ID。
  pub id: u64,
  /// リポジトリ。
  pub repo: u64,
  /// 状態。
  pub status: WorkerSlotState,
  /// 担当中のタスク。
  pub current_task: Option<u64>,
  /// ローカル両端キュー（集合、昇順）。
  pub local_deque: Vec<u64>,
  /// 中断した世代（昇順）。
  pub interrupted_epochs: Vec<u64>,
}

impl QuintWorker {
  /// レコードから読む。
  pub fn parse(value: &ItfValue) -> Result<Self, String> {
    Ok(Self {
      id: value.field("id")?.uint()?,
      repo: value.field("repo")?.uint()?,
      status: QuintTags::worker_status(value.field("status")?.unit_tag()?)?,
      current_task: value.field("current_task")?.option()?.map(ItfValue::uint).transpose()?,
      local_deque: value.field("local_deque")?.uint_set()?,
      interrupted_epochs: value.field("interrupted_epochs")?.uint_set()?,
    })
  }
}

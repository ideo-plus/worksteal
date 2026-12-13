//! 再取得義務における PR 対象の適用済み証拠。

use super::StoreError;
use super::column_codec::corrupt;
use crate::TaskUlid;

const UNLINKED_TAG: &str = "unlinked";
const CLOSED_UNMERGED_TAG: &str = "closed_unmerged";

/// PR 対象に対して確認された証拠の種類。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrCoverage {
  /// 所有タスクへ適用済みの PR 観測。
  Task(TaskUlid),
  /// 所有タスクも閉鎖参照もない正常な PR 観測。
  Unlinked,
  /// 未マージでの閉鎖が確認された PR 観測。
  ClosedUnmerged,
}

impl PrCoverage {
  pub(super) fn encode(&self) -> &str {
    match self {
      | Self::Task(id) => id.as_str(),
      | Self::Unlinked => UNLINKED_TAG,
      | Self::ClosedUnmerged => CLOSED_UNMERGED_TAG,
    }
  }

  pub(super) fn decode(value: Option<String>) -> Result<Option<Self>, StoreError> {
    match value.as_deref() {
      | None => Ok(None),
      | Some(UNLINKED_TAG) => Ok(Some(Self::Unlinked)),
      | Some(CLOSED_UNMERGED_TAG) => Ok(Some(Self::ClosedUnmerged)),
      | Some(raw) => TaskUlid::parse(raw).map(|id| Some(Self::Task(id))).map_err(|_| corrupt("covered_pr_task", raw)),
    }
  }
}

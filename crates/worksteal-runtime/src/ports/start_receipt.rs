//! 起動の dispatch をどの応答から得たか。
use super::DispatchId;

/// 元の worker-start 成功応答だけが、ゲート記録待ちを無関係な非ゲート配送から切り離せる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartReceipt {
  /// 今送った worker-start が返した ID。
  Direct(DispatchId),
  /// 一覧で確認した ID、または取得元を証明できない ID。
  Located(DispatchId),
  /// 今回の起動を送る前に、停止要求と既存 dispatch を同じ照合で確認した。
  LocatedAtStop(DispatchId),
}

impl StartReceipt {
  /// 今回の worker-start を送る前に既存の担当が見つかった場合の受領結果。
  pub(crate) fn found_before_start(id: DispatchId, stopping: bool) -> Self {
    if stopping { Self::LocatedAtStop(id) } else { Self::Located(id) }
  }

  /// 起動前の照合中に停止した場合だけ、未使用の試行予約を一つ戻す。
  pub(crate) const fn used_attempts(&self, reserved: u32) -> u32 {
    match self {
      | Self::LocatedAtStop(_) => reserved.saturating_sub(1),
      | Self::Direct(_) | Self::Located(_) => reserved,
    }
  }

  /// dispatch ID を取り出す。
  pub fn into_id(self) -> DispatchId {
    match self {
      | Self::Direct(id) | Self::Located(id) | Self::LocatedAtStop(id) => id,
    }
  }
}

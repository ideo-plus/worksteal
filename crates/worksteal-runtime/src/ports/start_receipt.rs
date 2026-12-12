//! 起動の dispatch をどの応答から得たか。
use super::DispatchId;

/// 元の worker-start 成功応答だけが、ゲート記録待ちを無関係な非ゲート配送から切り離せる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartReceipt {
  /// 今送った worker-start が返した ID。
  Direct(DispatchId),
  /// 一覧で確認した ID、または取得元を証明できない ID。
  Located(DispatchId),
}

impl StartReceipt {
  /// dispatch ID を取り出す。
  pub fn into_id(self) -> DispatchId {
    match self {
      | Self::Direct(id) | Self::Located(id) => id,
    }
  }
}

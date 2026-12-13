//! 担当 Orca Bot への連絡口。

use super::{LieutenantMessage, PortError};

/// 担当 Orca Bot へ連絡を送る。
pub trait LieutenantNotifierPort {
  /// 1 通送る。本文に冪等キーを含め、受け手が重複を除けるようにする。
  fn deliver(&mut self, message: &LieutenantMessage) -> Result<(), PortError>;
}

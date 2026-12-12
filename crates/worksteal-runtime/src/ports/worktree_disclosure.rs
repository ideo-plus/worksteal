//! 引き継げない未 push 差分の通知に載せる元の作業ツリーと、その開示先の経路。

use crate::{EscalationChannel, WorktreePath};

/// 引き継げない未 push 差分の元の作業ツリーと、通知の生成時に確定した経路。
///
/// パスはこの経路（宛先は同じ通知の `target_bot`）でだけ開示する。配送の時点の設定が違えば送らずに保留する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeDisclosure {
  /// 元の作業ツリー。
  pub path: WorktreePath,
  /// 生成時の `escalation.channel`。
  pub channel: EscalationChannel,
}

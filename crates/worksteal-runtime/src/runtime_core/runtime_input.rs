//! 核が受け付ける入力の全群。

use super::{ConfigInput, ControlInput, DeliveryInput, GateInput, HeartbeatInput, ObservationInput, TimerInput};

/// 入力を送り手ごとの群に分ける（1 つの `match` の腕を少なく保つ）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeInput {
  /// タイマー。
  Timer(TimerInput),
  /// GitHub の観測（ポーリング・即時リコンシリエーション・Webhook）。
  Observation(ObservationInput),
  /// ワーカーとホスト資源の標本。
  Heartbeat(HeartbeatInput),
  /// 外部判定（起動前ゲート・作業ツリー検査）の結果。
  Gate(GateInput),
  /// Outbox の配送結果。
  Delivery(DeliveryInput),
  /// 制御ソケットからの操作。
  Control(ControlInput),
  /// 設定の再読込。
  Config(ConfigInput),
  /// hydrate の直後に 1 回（プールの整合と配送中の行の復旧）。
  Restarted,
}

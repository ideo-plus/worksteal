//! 常駐デーモンの結合試験（実 Unix ソケット・実 TCP ループバック・単一イベントループ・決定論フェイク）。

mod control_scenarios;
mod first_tick_scenarios;
mod harness;
mod metrics_scenarios;
mod reload_scenarios;
mod shutdown_scenarios;
mod w2_scenarios;

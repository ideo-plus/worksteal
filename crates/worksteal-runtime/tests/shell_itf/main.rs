//! Imperative Shell 境界（配送回復・停止）専用の Quint ITF リプレイ試験。
//!
//! 既存の `ItfTrace`・`ItfState`・`ItfValue` と `mbt::actionTaken` / `mbt::nondetPicks` を再利用しつつ、
//! `HarnessMirror` 依存の `TraceReplay`（`tests/mbt/`）とは完全に独立した Shell 専用ドライバとして構成する。

mod action_map;
mod expected_state;
mod fake_orca_env;
mod fault_injection;
#[path = "../mbt/itf_state.rs"]
mod itf_state;
#[path = "../mbt/itf_trace.rs"]
mod itf_trace;
#[path = "../mbt/itf_value.rs"]
mod itf_value;
mod observation;
mod replay_driver;
mod scenarios;

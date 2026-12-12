//! Transactional Outbox の配送状態機械（6 状態・指数バックオフ・配送前フェンシング・再起動復旧）。

mod delivery_outcome;
mod interrupt_order;
mod launch_order;
mod outbox_key;
mod outbox_ledger;
mod outbox_payload;
mod outbox_record;
mod outbox_status;
mod outbox_transition;
mod retry_schedule;
mod stored_payload;

pub use delivery_outcome::DeliveryOutcome;
pub use interrupt_order::InterruptOrder;
pub use launch_order::LaunchOrder;
pub(crate) use outbox_key::{
  dead_letter_key, effect_key, handover_key, interrupt_key, reload_failed_key, snapshot_unavailable_key, spawn_key,
};
pub use outbox_ledger::OutboxLedger;
pub use outbox_payload::OutboxPayload;
pub use outbox_record::OutboxRecord;
pub use outbox_status::OutboxStatus;
pub use outbox_transition::OutboxTransition;
pub use retry_schedule::RetrySchedule;
pub(crate) use stored_payload::{decode_payload, encode_payload};

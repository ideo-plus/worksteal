//! SQLite（WAL）による永続化。1 ステップ＝1 トランザクションで、状態・Outbox・監査を原子的に書く。

mod column_codec;
mod hydration_input;
mod lease_record;
mod outbox_payload;
mod pool_record;
mod schema_ddl;
mod slot_record;
mod sqlite_store;
mod state_reader;
mod step_writer;
mod store_error;
mod task_record;

pub use hydration_input::HydrationInput;
pub use lease_record::LeaseRecord;
pub use pool_record::PoolRecord;
pub use slot_record::SlotRecord;
pub use sqlite_store::SqliteStore;
pub use store_error::StoreError;
pub use task_record::TaskRecord;

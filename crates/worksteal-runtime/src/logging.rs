//! 構造化ログ（JSON 1 行。`ts`・`level`・`event`・`repo`・`task`・`epoch`・`code`・`port`・`duration_ms`・`msg`）。

mod log_event;
mod log_record;
mod log_sink;

pub use log_event::LogEvent;
pub use log_record::LogRecord;
pub use log_sink::LogSink;

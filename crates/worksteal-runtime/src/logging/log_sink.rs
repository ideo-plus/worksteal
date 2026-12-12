//! 構造化ログの書き出し口（1 行 1 JSON）。

use core::fmt;
use std::io::Write;

use super::LogRecord;
use crate::LogLevel;

/// 出力レベル以下の重要度の記録だけを書く。書き込みの失敗は無視する（ログで止まらない）。
pub struct LogSink<W = Box<dyn Write + Send>> {
  out: W,
  level: LogLevel,
}

impl LogSink {
  /// `out` へ書く口を作る。
  pub fn new(out: Box<dyn Write + Send>, level: LogLevel) -> Self {
    Self { out, level }
  }

  /// 標準エラーへ書く口。
  pub fn stderr(level: LogLevel) -> Self {
    Self::new(Box::new(std::io::stderr()), level)
  }
}

impl<W: Write> LogSink<W> {
  /// 指定された出力先に構造化ログを書く。
  pub fn from_writer(out: W, level: LogLevel) -> Self {
    Self { out, level }
  }

  pub(crate) fn reborrow(&mut self) -> LogSink<&mut W> {
    LogSink::from_writer(&mut self.out, self.level)
  }

  /// 出力レベルを変える（`daemon.log_level` のホット再読込）。
  pub const fn set_level(&mut self, level: LogLevel) {
    self.level = level;
  }

  /// 記録を 1 行書く。
  pub fn emit(&mut self, record: &LogRecord) {
    if rank(record.event.level()) <= rank(self.level) {
      let _ = writeln!(self.out, "{}", record.to_json_line());
      let _ = self.out.flush();
    }
  }
}

const fn rank(level: LogLevel) -> u8 {
  match level {
    | LogLevel::Error => 0,
    | LogLevel::Warn => 1,
    | LogLevel::Info => 2,
    | LogLevel::Debug => 3,
    | LogLevel::Trace => 4,
  }
}

impl<W> fmt::Debug for LogSink<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("LogSink").field("level", &self.level).finish_non_exhaustive()
  }
}

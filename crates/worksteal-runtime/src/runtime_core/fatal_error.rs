//! 核を続けられない失敗。

use core::fmt;

use crate::{GatewayError, StoreError};

/// 確定（永続化）の失敗。メモリと DB の一致を保てないので、ドライバはプロセスを終了して DB から復元する。
#[derive(Debug)]
pub enum FatalError {
  /// 永続化に失敗した。
  Store(StoreError),
  /// 永続化したステップを確定できなかった。
  Gateway(GatewayError),
  /// 確定する行を組めなかった（設定と状態の食い違い）。
  Inconsistent(String),
}

impl fmt::Display for FatalError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::Store(error) => write!(f, "persisting failed: {error}"),
      | Self::Gateway(error) => write!(f, "committing failed: {error}"),
      | Self::Inconsistent(detail) => write!(f, "inconsistent runtime state: {detail}"),
    }
  }
}

impl std::error::Error for FatalError {}

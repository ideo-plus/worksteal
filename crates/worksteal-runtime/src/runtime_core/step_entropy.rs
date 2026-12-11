//! 核の中で新しいタスクのキーを作るための決定的な乱数部。

use sha2::{Digest, Sha256};

use crate::{EntropySource, UlidError};

/// 通し番号の SHA-256 から ULID の乱数部を作る。核は I/O を持たないので OS の乱数を使わない。
/// 一意性は `MonotonicUlidGenerator` の単調性（同じミリ秒なら +1）と、復元時の最大キーからの再開で守る。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StepEntropy {
  counter: u64,
}

impl EntropySource for StepEntropy {
  fn fill(&mut self, buf: &mut [u8; 10]) -> Result<(), UlidError> {
    self.counter = self.counter.wrapping_add(1);
    let digest = Sha256::digest(self.counter.to_be_bytes());
    buf.copy_from_slice(&digest[..10]);
    Ok(())
  }
}

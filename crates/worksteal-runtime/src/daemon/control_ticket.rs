//! 制御要求の受け渡しの札（受信口のスレッドとループの間で、期限切れの要求を核へ通さないための原子変数）。

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

const OPEN: u8 = 0;
const CLAIMED: u8 = 1;
const ABANDONED: u8 = 2;

/// 受信口は期限まで応答を待ち、過ぎたら札を放棄して `Timeout` を返す。ループは取り出したときに札を着手にする。
/// 先に取った側が決めるので、`Timeout` を返した要求は核へ通らない（REV46-003）。
#[derive(Debug, Clone)]
pub struct ControlTicket {
  deadline: Instant,
  state: Arc<AtomicU8>,
}

impl ControlTicket {
  /// 今から `within` の期限の札。
  pub fn new(within: Duration) -> Self {
    let now = Instant::now();
    Self { deadline: now.checked_add(within).unwrap_or(now), state: Arc::new(AtomicU8::new(OPEN)) }
  }

  /// 期限までの残り（過ぎていれば 0）。
  pub fn remaining(&self) -> Duration {
    self.deadline.saturating_duration_since(Instant::now())
  }

  /// ループ側：期限内で、まだ放棄されていなければ着手にして真を返す。偽なら要求を捨てる。
  pub fn claim(&self) -> bool {
    Instant::now() <= self.deadline && self.swap_open(CLAIMED)
  }

  /// 受信口側：まだ着手されていなければ放棄にして真を返す。偽ならループが着手済みなので応答を待つ。
  pub fn abandon(&self) -> bool {
    self.swap_open(ABANDONED)
  }

  fn swap_open(&self, to: u8) -> bool {
    self.state.compare_exchange(OPEN, to, Ordering::AcqRel, Ordering::Acquire).is_ok()
  }
}

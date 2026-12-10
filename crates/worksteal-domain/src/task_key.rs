//! ULID（128 bit）の純粋整数表現によるタスクサロゲートキー。

/// 128 bit ULID を上位・下位 64 bit 整数で表現するタスクキー。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TaskKey {
  hi: u64,
  lo: u64,
}

impl TaskKey {
  /// 上位 64 bit と下位 64 bit から `TaskKey` を構築する。
  pub const fn new(hi: u64, lo: u64) -> Self {
    Self { hi, lo }
  }

  /// 上位 64 bit を返す。
  pub const fn hi(self) -> u64 {
    self.hi
  }

  /// 下位 64 bit を返す。
  pub const fn lo(self) -> u64 {
    self.lo
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn task_key_orders_lexicographically_by_hi_then_lo() {
    let earlier = TaskKey::new(10, 20);
    let later_lo = TaskKey::new(10, 21);
    let later_hi = TaskKey::new(11, 0);
    assert!(earlier < later_lo);
    assert!(later_lo < later_hi);
    assert_eq!(earlier.hi(), 10);
    assert_eq!(earlier.lo(), 20);
  }
}

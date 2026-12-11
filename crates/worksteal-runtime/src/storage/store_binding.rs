//! `SqliteStore` の実体ごとに一意な識別子。ステップの準備・永続化・確定が同じストアに属することを照合する。

use core::sync::atomic::{AtomicU64, Ordering};

static NEXT_BINDING: AtomicU64 = AtomicU64::new(1);

/// `SqliteStore::open` のたびにプロセス内で新しく発行する値。`load` で `CoreGateway` へ渡り、`PreparedStep` に
/// 刻まれる。同じ `commit_seq` を持つ別のストア・別のゲートウェイのステップを取り違えないために使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoreBinding(u64);

impl StoreBinding {
  pub(super) fn fresh() -> Self {
    Self(NEXT_BINDING.fetch_add(1, Ordering::Relaxed))
  }
}

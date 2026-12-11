//! `SqliteStore::load` が返す行データ（ドメイン集約は組まない。組むのは `core_gateway::hydrate`）。

use worksteal_domain::FencingEpoch;

use super::{PoolRecord, StoreBinding};

/// 永続化済みの全状態を行の単位で写した DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HydrationInput {
  /// `scheduler_meta.next_epoch`（巻き戻さずに復元する）。
  pub next_epoch: FencingEpoch,
  /// `scheduler_meta.global_paused`。
  pub global_paused: bool,
  /// `scheduler_meta.commit_seq`（コミット済みステップ数。`PreparedStep` の楽観的並行制御に使う）。
  pub commit_seq: u64,
  /// `repo_key` 昇順のプール。
  pub pools: Vec<PoolRecord>,
  /// 読んだストアの識別子（復元した `CoreGateway` はこのストアにだけ書ける）。
  pub(crate) binding: StoreBinding,
}

//! `SqliteStore::load` が返す行データ（ドメイン集約は組まない。組むのは `core_gateway::hydrate`）。

use worksteal_domain::FencingEpoch;

use super::{PoolRecord, StoreBinding, StoreError};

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

impl HydrationInput {
  /// まだ DB が無いときの初期状態（新規の DB を作って読んだ値と同じ。`next_epoch` は 1、プール無し）。
  pub fn empty() -> Result<Self, StoreError> {
    let next_epoch = FencingEpoch::new(1)
      .map_err(|_| StoreError::Corrupt { column: "scheduler_meta.next_epoch", value: "1".into() })?;
    Ok(Self { next_epoch, global_paused: false, commit_seq: 0, pools: Vec::new(), binding: StoreBinding::fresh() })
  }
}

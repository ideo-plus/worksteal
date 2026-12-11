//! `CoreGateway::prepare`・`commit` の失敗理由。

use core::fmt;

use worksteal_domain::DomainError;

use crate::{IdError, RepoId, WorkerId};

/// 遷移を準備・確定できなかった理由。いずれの場合もメモリ状態は変わらない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayError {
  /// 登録されていないリポジトリ。
  UnknownRepo(RepoId),
  /// 登録されていないワーカー。
  UnknownWorker(WorkerId),
  /// ドメインの遷移が拒否した。
  Rejected(DomainError),
  /// 整数キーを発行できなかった。
  Interning(IdError),
  /// `PreparedStep` を準備した後に別のステップが確定した。
  StaleStep {
    /// `PreparedStep` の基点。
    prepared_at: u64,
    /// 現在の確定済みステップ数。
    current: u64,
  },
  /// `PersistedStep` が、このゲートウェイを復元したストアとは別のストアで永続化された。
  ForeignStep,
  /// `prepare_batch` の複数のコマンドが、別々のプールでイベントや効果を出した（1 ステップの効果は 1 プールに限る）。
  MixedOutcomes,
}

impl fmt::Display for GatewayError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::UnknownRepo(repo) => write!(f, "unknown repository `{repo}`"),
      | Self::UnknownWorker(worker) => write!(f, "unknown worker `{worker}`"),
      | Self::Rejected(error) => write!(f, "domain transition rejected: {error:?}"),
      | Self::Interning(error) => write!(f, "key interning failed: {error}"),
      | Self::StaleStep { prepared_at, current } => {
        write!(f, "prepared step is based on commit {prepared_at}, but commit {current} is current")
      },
      | Self::ForeignStep => f.write_str("persisted step belongs to another store"),
      | Self::MixedOutcomes => f.write_str("a batch produced events or effects in more than one pool"),
    }
  }
}

impl std::error::Error for GatewayError {}

impl From<DomainError> for GatewayError {
  fn from(error: DomainError) -> Self {
    Self::Rejected(error)
  }
}

impl From<IdError> for GatewayError {
  fn from(error: IdError) -> Self {
    Self::Interning(error)
  }
}

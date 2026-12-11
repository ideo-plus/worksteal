//! 起動時の復元（hydrate）を止める失敗。

use core::fmt;

use worksteal_domain::DomainError;

use crate::{IdError, RepoId};

/// 永続化済みの状態を `SchedulerState` へ戻せない理由。自動修復はせず、終了コード 3 で起動を止める。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HydrateError {
  /// `SchedulerState::add_pool` が拒否した（`PoolNotWellFormed` など）。
  PoolRejected {
    /// 拒否されたプール。
    repo: RepoId,
    /// ドメインの判定。
    error: DomainError,
    /// どの整合条件が破れているかの詳細（Shell 側の検査結果）。
    diagnostics: Vec<String>,
  },
  /// 識別子とキーの対応が重複している。
  ConflictingKey(IdError),
}

impl HydrateError {
  /// プロセスの終了コード（Fail-First で起動を止める 3）。
  pub const fn exit_code(&self) -> u8 {
    3
  }
}

impl fmt::Display for HydrateError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::PoolRejected { repo, error, diagnostics } => {
        write!(f, "persisted pool `{repo}` was rejected ({error:?})")?;
        for line in diagnostics {
          write!(f, "\n  - {line}")?;
        }
        Ok(())
      },
      | Self::ConflictingKey(error) => write!(f, "persisted key mapping is inconsistent: {error}"),
    }
  }
}

impl std::error::Error for HydrateError {}

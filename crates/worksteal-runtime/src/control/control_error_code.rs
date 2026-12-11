//! 制御ソケットの `error.code`（ドメインの拒否・要求の不正・設定・実行環境）と、CLI の終了コードへの対応。

use worksteal_domain::DomainError;

use crate::GatewayError;

const DOMAIN: [(DomainError, &str); 18] = [
  (DomainError::ZeroIdentifier, "ZeroIdentifier"),
  (DomainError::EpochOverflow, "EpochOverflow"),
  (DomainError::OutOfRange, "OutOfRange"),
  (DomainError::DuplicateTaskKey, "DuplicateTaskKey"),
  (DomainError::DuplicateWorkerKey, "DuplicateWorkerKey"),
  (DomainError::DuplicateRepoKey, "DuplicateRepoKey"),
  (DomainError::IssueAlreadyOwned, "IssueAlreadyOwned"),
  (DomainError::PrAlreadyLinked, "PrAlreadyLinked"),
  (DomainError::TaskNotFound, "TaskNotFound"),
  (DomainError::WorkerNotFound, "WorkerNotFound"),
  (DomainError::RepoNotFound, "RepoNotFound"),
  (DomainError::InvalidStateTransition, "InvalidStateTransition"),
  (DomainError::StaleEpoch, "StaleEpoch"),
  (DomainError::WorkerCapacityExceeded, "WorkerCapacityExceeded"),
  (DomainError::MaxWorkersShrinkBelowBusy, "MaxWorkersShrinkBelowBusy"),
  (DomainError::InvalidRetryPolicy, "InvalidRetryPolicy"),
  (DomainError::RepoHasBusyWorkers, "RepoHasBusyWorkers"),
  (DomainError::PoolNotWellFormed, "PoolNotWellFormed"),
];

const SHELL: [(ControlErrorCode, &str); 10] = [
  (ControlErrorCode::UnsupportedVersion, "UnsupportedVersion"),
  (ControlErrorCode::MalformedRequest, "MalformedRequest"),
  (ControlErrorCode::UnknownCommand, "UnknownCommand"),
  (ControlErrorCode::ConfigInvalid, "ConfigInvalid"),
  (ControlErrorCode::RestartRequired, "RestartRequired"),
  (ControlErrorCode::Busy, "Busy"),
  (ControlErrorCode::Timeout, "Timeout"),
  (ControlErrorCode::ShuttingDown, "ShuttingDown"),
  (ControlErrorCode::DryRun, "DryRun"),
  (ControlErrorCode::Internal, "Internal"),
];

/// 応答の `error.code`。名前は `DomainError` の変種名と、設計書 §4.2 の固定の名前だけ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlErrorCode {
  /// ドメインの拒否（変種名をそのまま出す）。
  Domain(DomainError),
  /// `v` が 1 でない。
  UnsupportedVersion,
  /// JSON・引数の形が崩れている、または値が範囲外。
  MalformedRequest,
  /// 知らない `cmd`。
  UnknownCommand,
  /// 再読込した設定が検証に通らない。
  ConfigInvalid,
  /// 再読込に再起動の要る変更が含まれる。
  RestartRequired,
  /// 受付の待ち行列が満杯。
  Busy,
  /// ループの応答が期限内に来なかった。
  Timeout,
  /// 停止の手順に入っている。
  ShuttingDown,
  /// `--dry-run` のデーモンは状態を変える要求を受け付けない。
  DryRun,
  /// 核が確定に失敗した（詳細はログにだけ出す）。
  Internal,
}

impl ControlErrorCode {
  /// 応答に書く名前。
  pub fn as_str(self) -> &'static str {
    match self {
      | Self::Domain(error) => DOMAIN.iter().find(|(e, _)| *e == error).map_or("Internal", |(_, name)| name),
      | code => SHELL.iter().find(|(c, _)| *c == code).map_or("Internal", |(_, name)| name),
    }
  }

  /// 名前から戻す（クライアント側）。
  pub fn parse(name: &str) -> Option<Self> {
    DOMAIN
      .iter()
      .find(|(_, n)| *n == name)
      .map(|(error, _)| Self::Domain(*error))
      .or_else(|| SHELL.iter().find(|(_, n)| *n == name).map(|(code, _)| *code))
  }

  /// CLI の終了コード（§4.3）：ドメインの拒否は 1、設定は 2、ほかの実行環境・版ずれは 3。
  pub const fn exit_code(self) -> u8 {
    match self {
      | Self::Domain(_) => 1,
      | Self::ConfigInvalid | Self::RestartRequired => 2,
      | _ => 3,
    }
  }

  /// 核の拒否を応答の符号にする。設定にないリポジトリは `RepoNotFound`、それ以外の内部の失敗は `Internal`。
  pub const fn from_gateway(error: &GatewayError) -> Self {
    match error {
      | GatewayError::Rejected(error) => Self::Domain(*error),
      | GatewayError::UnknownRepo(_) => Self::Domain(DomainError::RepoNotFound),
      | GatewayError::UnknownWorker(_) => Self::Domain(DomainError::WorkerNotFound),
      | _ => Self::Internal,
    }
  }
}

#[cfg(test)]
mod tests {
  use worksteal_domain::DomainError;

  use super::{ControlErrorCode, DOMAIN, SHELL};

  #[test]
  fn every_code_round_trips_through_its_name() {
    for code in DOMAIN.iter().map(|(e, _)| ControlErrorCode::Domain(*e)).chain(SHELL.iter().map(|(c, _)| *c)) {
      assert_eq!(ControlErrorCode::parse(code.as_str()), Some(code));
    }
    for (error, name) in DOMAIN {
      assert_eq!(format!("{error:?}"), name, "domain codes are the variant names");
    }
    assert_eq!(ControlErrorCode::Domain(DomainError::StaleEpoch).exit_code(), 1);
    assert_eq!(ControlErrorCode::RestartRequired.exit_code(), 2);
    assert_eq!(ControlErrorCode::DryRun.exit_code(), 3);
  }
}

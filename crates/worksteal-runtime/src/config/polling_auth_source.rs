//! 定期 GraphQL ポーリングの資格情報の取得元（`polling.auth_source` と `polling.token_env`）。

use super::EnvVarName;

/// `gh` へ渡す資格情報の取得元。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollingAuthSource {
  /// `gh` CLI に保存された資格情報を使う。
  GhCli,
  /// 指定した環境変数のトークンを使う。
  TokenEnv(EnvVarName),
}

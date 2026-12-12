//! 秘密の環境変数を読まないオフラインの経路（`status --offline`・`acknowledge-orca-run`）の検証で使う環境。

use crate::{EnvLookup, EnvVarName};

/// どの環境変数も設定済みとして扱う（値は読まない）。運用者のシェルに `webhook.secret_env`・`polling.token_env` の
/// 環境変数が無くても、秘密を使わない経路の検証に通す。
#[derive(Debug, Clone, Copy, Default)]
pub struct SecretsNotRead;

impl EnvLookup for SecretsNotRead {
  fn is_set(&self, _name: &EnvVarName) -> bool {
    true
  }
}

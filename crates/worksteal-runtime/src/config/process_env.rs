//! 実プロセスの環境変数を参照する `EnvLookup` 実装。

use super::{EnvLookup, EnvVarName};

/// `std::env` を読む本番用の環境変数参照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessEnv;

impl EnvLookup for ProcessEnv {
  fn is_set(&self, name: &EnvVarName) -> bool {
    std::env::var_os(name.as_str()).is_some_and(|value| !value.is_empty())
  }
}

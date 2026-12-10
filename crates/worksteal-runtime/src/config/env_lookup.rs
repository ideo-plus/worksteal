//! 必須環境変数の有無を問い合わせる注入可能なインターフェース。

use super::EnvVarName;

/// 環境変数が設定済みかどうかだけを答える（値は返さない）。
pub trait EnvLookup {
  /// `name` が空でない値で設定されていれば `true` を返す。
  fn is_set(&self, name: &EnvVarName) -> bool;
}

//! 再読込の時点の環境変数名の集合（値は持たない）。

use std::collections::BTreeSet;

use crate::{EnvLookup, EnvVarName};

/// 設定された環境変数の名前だけを写したもの。秘密の値は核へ入れない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvSnapshot {
  names: BTreeSet<String>,
}

impl EnvSnapshot {
  /// 名前の集合から作る。
  pub fn from_names<I: IntoIterator<Item = S>, S: Into<String>>(names: I) -> Self {
    Self { names: names.into_iter().map(Into::into).collect() }
  }

  /// 現在のプロセスの環境変数名を写す（ドライバだけが呼ぶ）。
  pub fn of_process() -> Self {
    Self { names: std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()).collect() }
  }
}

impl EnvLookup for EnvSnapshot {
  fn is_set(&self, name: &EnvVarName) -> bool {
    self.names.contains(name.as_str())
  }
}

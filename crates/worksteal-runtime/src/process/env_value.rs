//! 子プロセスへ渡す環境変数の値。

use core::fmt;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use crate::SecretValue;

/// 子プロセスへ渡す環境変数の値。`Debug` は秘密の値を伏せる。
pub enum EnvValue {
  /// 平文の値。
  Plain(String),
  /// 秘密の値（トークンなど）。
  Secret(SecretValue),
}

impl EnvValue {
  /// 子プロセスの環境へ渡す形で借用する。
  pub fn as_os_str(&self) -> &OsStr {
    match self {
      | Self::Plain(text) => OsStr::new(text),
      | Self::Secret(secret) => OsStr::from_bytes(secret.as_bytes()),
    }
  }
}

impl fmt::Debug for EnvValue {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::Plain(text) => f.debug_tuple("Plain").field(text).finish(),
      | Self::Secret(_) => f.write_str("Secret(<redacted>)"),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::EnvValue;
  use crate::SecretValue;

  #[test]
  fn debug_redacts_secret_but_not_plain() {
    let secret = EnvValue::Secret(SecretValue::from_string("ghp_dummy_value".to_string()).expect("non-empty"));
    let rendered = format!("{secret:?}");
    assert!(!rendered.contains("ghp_dummy_value"));
    assert_eq!(rendered, "Secret(<redacted>)");
    assert_eq!(format!("{:?}", EnvValue::Plain("C".to_string())), "Plain(\"C\")");
    assert_eq!(secret.as_os_str(), "ghp_dummy_value");
  }
}

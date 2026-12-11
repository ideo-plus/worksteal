//! 正規化した検証済み設定内容の SHA-256 ハッシュ。

use core::fmt;

use sha2::{Digest, Sha256};

/// 検証済み設定の正規形（既定値適用後の全フィールド）に対する SHA-256。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConfigHash([u8; 32]);

impl ConfigHash {
  /// `(フィールドパス, 正規化値)` の列を長さ接頭辞つきで連結してハッシュする。
  pub(crate) fn of_entries(entries: &[(String, String)]) -> Self {
    let mut hasher = Sha256::new();
    for (path, value) in entries {
      hasher.update(format!("{}:{path}={}:{value}\n", path.len(), value.len()).as_bytes());
    }
    Self(hasher.finalize().into())
  }

  /// `to_hex` の表現から復元する。64 桁の 16 進でなければ `None`。
  pub(crate) fn from_hex(text: &str) -> Option<Self> {
    if text.len() != 64 {
      return None;
    }
    let mut bytes = [0_u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
      *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(Self(bytes))
  }

  /// 64 桁の小文字 16 進表現を返す。
  pub fn to_hex(&self) -> String {
    self.0.iter().map(|b| format!("{b:02x}")).collect()
  }
}

impl fmt::Display for ConfigHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.to_hex())
  }
}

//! トークンや共有シークレットを保持する秘密値。

use std::hint::black_box;

/// 空でない秘密のバイト列。
///
/// `Debug`・`Display`・`Serialize` を実装しないため、ログ・メトリクス・`#[derive(Debug)]` の構造体へ
/// 誤って書き出せない。`Clone` も実装しないので、複製は `as_bytes` を経た明示的な操作になる。
/// 破棄時に内部バッファを 0 で上書きする（子プロセスの環境へ渡したときに標準ライブラリが作る複製は対象外）。
pub struct SecretValue(Vec<u8>);

impl SecretValue {
  /// 所有権ごとバイト列を受け取る。空なら `None`。
  pub fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
    if bytes.is_empty() {
      return None;
    }
    Some(Self(bytes))
  }

  /// 所有権ごと文字列を受け取る（バッファを複製しない）。空なら `None`。
  pub fn from_string(text: String) -> Option<Self> {
    Self::from_bytes(text.into_bytes())
  }

  /// 秘密のバイト列を借用する。
  pub fn as_bytes(&self) -> &[u8] {
    &self.0
  }

  fn wipe(&mut self) {
    for byte in self.0.iter_mut() {
      *byte = 0;
    }
    black_box(&mut self.0);
  }
}

impl Drop for SecretValue {
  fn drop(&mut self) {
    self.wipe();
  }
}

#[cfg(test)]
mod tests {
  use super::SecretValue;

  #[test]
  fn rejects_empty_input() {
    assert!(SecretValue::from_bytes(Vec::new()).is_none());
    assert!(SecretValue::from_string(String::new()).is_none());
  }

  #[test]
  fn keeps_bytes_until_dropped() {
    let secret = SecretValue::from_string("s3cr3t".to_string()).expect("non-empty");
    assert_eq!(secret.as_bytes(), b"s3cr3t");
  }

  #[test]
  fn wipe_overwrites_every_byte_with_zero() {
    let mut secret = SecretValue::from_bytes(vec![0xAB; 64]).expect("non-empty");
    secret.wipe();
    assert_eq!(secret.as_bytes(), &[0u8; 64][..]);
  }
}

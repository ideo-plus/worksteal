//! 26 文字 Crockford Base32 の ULID 文字列と `TaskKey { hi, lo }` の全単射コーデック。

use core::fmt;

use worksteal_domain::TaskKey;

use super::UlidError;

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const ULID_LEN: usize = 26;

/// 正規化済み（大文字）の 26 文字 ULID。固定幅・字母が ASCII 昇順なので、文字列の辞書順は `TaskKey` の順と一致する。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskUlid(String);

impl TaskUlid {
  /// 文字列を厳格に解析する。小文字・`I`・`L`・`O`・`U` を正規化せず拒否する（Fail-First）。
  ///
  /// 検査順は `Length`（バイト長）→ `InvalidChar`（字母外のバイト）→ `Overflow`（先頭文字が `'7'` 超）とする。
  pub fn parse(text: &str) -> Result<Self, UlidError> {
    let bytes = text.as_bytes();
    if bytes.len() != ULID_LEN {
      return Err(UlidError::Length { len: bytes.len() });
    }
    if let Some(index) = bytes.iter().position(|b| digit_value(*b).is_none()) {
      return Err(UlidError::InvalidChar { index });
    }
    if bytes[0] > b'7' {
      return Err(UlidError::Overflow);
    }
    Ok(Self(text.to_string()))
  }

  /// `TaskKey` を 26 文字へ符号化する。2^128 通りすべてが正当な ULID に対応する。
  pub fn from_key(key: TaskKey) -> Self {
    let mut value = (u128::from(key.hi()) << 64) | u128::from(key.lo());
    let mut out = [b'0'; ULID_LEN];
    for slot in out.iter_mut().rev() {
      *slot = ALPHABET[(value & 0x1f) as usize];
      value >>= 5;
    }
    Self(out.iter().map(|b| char::from(*b)).collect())
  }

  /// `TaskKey` へ復号する。
  pub fn to_key(&self) -> TaskKey {
    let value = self.0.bytes().fold(0_u128, |acc, b| (acc << 5) | u128::from(digit_value(b).unwrap_or(0)));
    TaskKey::new((value >> 64) as u64, value as u64)
  }

  /// 26 文字の文字列表現を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for TaskUlid {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

fn digit_value(byte: u8) -> Option<u8> {
  ALPHABET.iter().position(|c| *c == byte).and_then(|i| u8::try_from(i).ok())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn extremes_round_trip() {
    let max = TaskKey::new(u64::MAX, u64::MAX);
    assert_eq!(TaskUlid::from_key(max).as_str(), "7ZZZZZZZZZZZZZZZZZZZZZZZZZ");
    assert_eq!(TaskUlid::from_key(TaskKey::new(0, 0)).as_str(), "00000000000000000000000000");
    assert_eq!(TaskUlid::parse("7ZZZZZZZZZZZZZZZZZZZZZZZZZ").map(|u| u.to_key()), Ok(max));
  }

  #[test]
  fn check_order_is_length_then_char_then_overflow() {
    assert_eq!(TaskUlid::parse("8ZZ"), Err(UlidError::Length { len: 3 }));
    assert_eq!(TaskUlid::parse("8ZZZZZZZZZZZZZZZZZZZZZZZZI"), Err(UlidError::InvalidChar { index: 25 }));
    assert_eq!(TaskUlid::parse("uZZZZZZZZZZZZZZZZZZZZZZZZZ"), Err(UlidError::InvalidChar { index: 0 }));
    assert_eq!(TaskUlid::parse("8ZZZZZZZZZZZZZZZZZZZZZZZZZ"), Err(UlidError::Overflow));
  }
}

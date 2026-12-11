//! `sysctl -n kern.num_files kern.maxfiles` の出力を千分率へ写す純関数。

use worksteal_domain::Permille;

use crate::{PortError, PortErrorKind};

const MAX_DIGITS: usize = 12;

/// 終了コード 0・標準エラーが空・ちょうど 2 行（末尾の改行は 1 つまで）の 1〜12 桁の数字で、
/// `maxfiles > 0` かつ `num_files <= maxfiles` のときだけ、使用比を切り上げの千分率で返す。
/// それ以外はすべて `Malformed`（上限値への置き換えは核が行う）。
pub fn parse_kern_num_files(code: i32, stdout: &[u8], stderr: &[u8]) -> Result<Permille, PortError> {
  let reject = |why: &str| PortError::new(PortErrorKind::Malformed, &format!("sysctl: {why}"));
  if code != 0 {
    return Err(reject("non-zero exit"));
  }
  if !stderr.is_empty() {
    return Err(reject("stderr is not empty"));
  }
  let text = std::str::from_utf8(stdout).map_err(|_| reject("stdout is not UTF-8"))?;
  let body = text.strip_suffix('\n').unwrap_or(text);
  let mut lines = body.split('\n');
  let (Some(num_line), Some(max_line), None) = (lines.next(), lines.next(), lines.next()) else {
    return Err(reject("expected exactly two lines"));
  };
  let (Some(num_files), Some(max_files)) = (parse_count(num_line), parse_count(max_line)) else {
    return Err(reject("expected 1 to 12 ASCII digits per line"));
  };
  if max_files == 0 || num_files > max_files {
    return Err(reject("num_files must be within 0..=maxfiles and maxfiles > 0"));
  }
  let ratio = (num_files * 1000).div_ceil(max_files);
  u16::try_from(ratio).ok().and_then(|raw| Permille::new(raw).ok()).ok_or_else(|| reject("ratio out of range"))
}

fn parse_count(line: &str) -> Option<u64> {
  let valid = !line.is_empty() && line.len() <= MAX_DIGITS && line.bytes().all(|b| b.is_ascii_digit());
  if valid { line.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::parse_kern_num_files;

  fn permille(stdout: &str) -> Option<u16> {
    parse_kern_num_files(0, stdout.as_bytes(), b"").ok().map(|p| p.get())
  }

  #[test]
  fn rounds_the_ratio_up() {
    assert_eq!(permille("87602\n491520\n"), Some(179));
    assert_eq!(permille("0\n491520\n"), Some(0));
    assert_eq!(permille("1\n491520"), Some(1));
    assert_eq!(permille("491520\n491520\n"), Some(1000));
    assert_eq!(permille("999999999999\n999999999999\n"), Some(1000));
  }

  #[test]
  fn rejects_every_shape_outside_the_contract() {
    for bad in [
      "",
      "\n",
      "87602\n",
      "87602\n491520\n\n",
      "1\n2\n3\n",
      "-1\n10\n",
      "1 \n10\n",
      "+1\n10\n",
      "1\n0\n",
      "11\n10\n",
      "1000000000000\n1000000000000\n",
      "１\n10\n",
      "1\r\n10\r\n",
    ] {
      assert_eq!(permille(bad), None, "{bad:?}");
    }
    assert!(parse_kern_num_files(1, b"87602\n491520\n", b"").is_err());
    assert!(parse_kern_num_files(0, b"87602\n491520\n", b"sysctl: unknown oid\n").is_err());
    assert!(parse_kern_num_files(0, &[0xff, b'\n', b'1'], b"").is_err());
  }

  proptest! {
    #[test]
    fn never_panics_and_stays_within_permille(code in any::<i32>(), out in prop::collection::vec(any::<u8>(), 0..64), err in prop::collection::vec(any::<u8>(), 0..4)) {
      if let Ok(value) = parse_kern_num_files(code, &out, &err) {
        prop_assert!(value.get() <= 1000);
      }
    }

    #[test]
    fn accepts_every_valid_pair(num in 0_u64..=999_999_999_999, extra in 0_u64..=999_999_999_999) {
      let max = num.saturating_add(extra).clamp(1, 999_999_999_999);
      let num = num.min(max);
      let value = parse_kern_num_files(0, format!("{num}\n{max}\n").as_bytes(), b"").expect("valid pair");
      prop_assert_eq!(u64::from(value.get()), (num * 1000).div_ceil(max));
    }
  }
}

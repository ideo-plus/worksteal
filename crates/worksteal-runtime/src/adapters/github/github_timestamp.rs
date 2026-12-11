//! GitHub の時刻文字列（`YYYY-MM-DDTHH:MM:SSZ`）を UNIX 秒へ変換する。

use worksteal_domain::TimestampSecs;

const SECS_PER_DAY: u64 = 86_400;
const DAYS_BEFORE_1970: u64 = 719_468;

/// `YYYY-MM-DDTHH:MM:SSZ`（年 1970〜9999、UTC）だけを受け付ける。
///
/// `Z` 以外のオフセット、小数秒、存在しない日付（うるう年でない 2 月 29 日など）、範囲外の時分秒は `None`
/// （呼び出し側は `Malformed` にする）。うるう秒（`60` 秒）は受け付けない。
pub fn parse_github_timestamp(text: &str) -> Option<TimestampSecs> {
  let bytes: &[u8; 20] = text.as_bytes().try_into().ok()?;
  let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':'), (19, b'Z')];
  if separators.iter().any(|(at, expected)| bytes.get(*at) != Some(expected)) {
    return None;
  }
  let [year, month, day, hour, minute, second] = fields(bytes)?;
  let valid_date = year >= 1970 && (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month);
  if !valid_date || hour > 23 || minute > 59 || second > 59 {
    return None;
  }
  let days = days_from_civil(year, month, day);
  Some(TimestampSecs::new(days * SECS_PER_DAY + hour * 3600 + minute * 60 + second))
}

/// 年・月・日・時・分・秒の数字欄。
fn fields(bytes: &[u8]) -> Option<[u64; 6]> {
  let spans = [(0, 4), (5, 2), (8, 2), (11, 2), (14, 2), (17, 2)];
  let mut out = [0u64; 6];
  for (slot, (start, len)) in out.iter_mut().zip(spans) {
    *slot = digits(bytes, start, len)?;
  }
  Some(out)
}

fn digits(bytes: &[u8], start: usize, len: usize) -> Option<u64> {
  bytes
    .get(start..start + len)?
    .iter()
    .try_fold(0u64, |acc, byte| byte.is_ascii_digit().then(|| acc * 10 + u64::from(byte - b'0')))
}

const fn is_leap(year: u64) -> bool {
  (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

const fn days_in_month(year: u64, month: u64) -> u64 {
  match month {
    | 2 if is_leap(year) => 29,
    | 2 => 28,
    | 4 | 6 | 9 | 11 => 30,
    | _ => 31,
  }
}

/// 1970-01-01 からの日数（Howard Hinnant の `days_from_civil`。年は 1970 以上なので符号なしで足りる）。
const fn days_from_civil(year: u64, month: u64, day: u64) -> u64 {
  let y = if month <= 2 { year - 1 } else { year };
  let era = y / 400;
  let yoe = y - era * 400;
  let shifted_month = if month > 2 { month - 3 } else { month + 9 };
  let doy = (153 * shifted_month + 2) / 5 + day - 1;
  let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
  era * 146_097 + doe - DAYS_BEFORE_1970
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::{days_in_month, parse_github_timestamp};

  fn secs(text: &str) -> Option<u64> {
    parse_github_timestamp(text).map(|t| t.get())
  }

  #[test]
  fn known_instants() {
    assert_eq!(secs("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(secs("2000-03-01T00:00:00Z"), Some(951_868_800));
    assert_eq!(secs("2026-12-11T23:51:53Z"), Some(1_797_033_113));
    assert_eq!(secs("9999-12-31T23:59:59Z"), Some(253_402_300_799));
  }

  #[test]
  fn leap_years_and_month_ends() {
    assert!(secs("2024-02-29T00:00:00Z").is_some());
    assert!(secs("2000-02-29T00:00:00Z").is_some());
    assert!(secs("1900-02-28T00:00:00Z").is_none(), "before 1970");
    assert!(secs("2100-02-29T00:00:00Z").is_none());
    assert!(secs("2023-02-29T00:00:00Z").is_none());
    assert!(secs("2024-04-31T00:00:00Z").is_none());
    assert!(secs("2024-04-30T00:00:00Z").is_some());
    assert!(secs("2024-06-30T00:00:00Z").is_some());
    assert!(secs("2024-06-31T00:00:00Z").is_none());
    assert!(secs("2024-12-31T00:00:00Z").is_some());
    assert!(secs("2024-13-01T00:00:00Z").is_none());
    assert!(secs("2024-00-10T00:00:00Z").is_none());
    assert!(secs("2024-01-00T00:00:00Z").is_none());
    assert_eq!(secs("2024-03-01T00:00:00Z").zip(secs("2024-02-29T00:00:00Z")).map(|(a, b)| a - b), Some(86_400));
  }

  #[test]
  fn rejects_offsets_fractions_and_bad_shapes() {
    for bad in [
      "2024-01-01T00:00:00+00:00",
      "2024-01-01T00:00:00.123Z",
      "2024-01-01T00:00:00z",
      "2024-01-01 00:00:00Z",
      "2024-01-01T24:00:00Z",
      "2024-01-01T23:60:00Z",
      "2024-01-01T23:59:60Z",
      "2024-1-01T00:00:00Z",
      "+024-01-01T00:00:00Z",
      "２０２４-01-01T00:00:00Z",
      "",
    ] {
      assert!(secs(bad).is_none(), "{bad}");
    }
  }

  proptest! {
    #[test]
    fn arbitrary_strings_never_panic(text in any::<String>()) {
      let _ = parse_github_timestamp(&text);
    }

    #[test]
    fn valid_components_round_trip_in_order(
      (year, month, day) in (1970u64..=9999, 1u64..=12)
        .prop_flat_map(|(year, month)| (Just(year), Just(month), 1u64..=days_in_month(year, month))),
      hour in 0u64..24, minute in 0u64..60, second in 0u64..60,
    ) {
      let text = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z");
      let parsed = secs(&text).expect("valid");
      let start_of_day = secs(&format!("{year:04}-{month:02}-{day:02}T00:00:00Z")).expect("valid day");
      prop_assert_eq!(parsed - start_of_day, hour * 3600 + minute * 60 + second);
      if day < days_in_month(year, month) {
        let next = secs(&format!("{year:04}-{month:02}-{:02}T00:00:00Z", day + 1)).expect("next day");
        prop_assert_eq!(next - start_of_day, 86_400);
      }
    }
  }
}

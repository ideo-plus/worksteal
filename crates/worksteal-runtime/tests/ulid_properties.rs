//! ULID コーデックと単調生成器の性質（P1〜P9）。

use proptest::prelude::*;
use worksteal_domain::TaskKey;
use worksteal_runtime::{EntropySource, MonotonicUlidGenerator, SqliteStore, TaskUlid, UlidError};

const ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn valid_ulid() -> impl Strategy<Value = String> {
  ("[0-7]", proptest::collection::vec(proptest::sample::select(ALPHABET.chars().collect::<Vec<_>>()), 25))
    .prop_map(|(head, rest)| format!("{head}{}", rest.into_iter().collect::<String>()))
}

fn key() -> impl Strategy<Value = TaskKey> {
  (any::<u64>(), any::<u64>()).prop_map(|(hi, lo)| TaskKey::new(hi, lo))
}

/// 試験用の決定的な乱数源（線形合同法）。
struct LcgEntropy(u64);

impl EntropySource for LcgEntropy {
  fn fill(&mut self, buf: &mut [u8; 10]) -> Result<(), UlidError> {
    for b in buf.iter_mut() {
      self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
      *b = (self.0 >> 56) as u8;
    }
    Ok(())
  }
}

/// 乱数部を常に最大値にする乱数源（同じミリ秒の 2 回目で桁あふれさせる）。
struct SaturatedEntropy;

impl EntropySource for SaturatedEntropy {
  fn fill(&mut self, buf: &mut [u8; 10]) -> Result<(), UlidError> {
    *buf = [0xff; 10];
    Ok(())
  }
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(1024))]

  /// P1：任意の `TaskKey` は符号化して解析すると元に戻る。
  #[test]
  fn p1_key_round_trips(k in key()) {
    let ulid = TaskUlid::from_key(k);
    prop_assert_eq!(TaskUlid::parse(ulid.as_str()).map(|u| u.to_key()), Ok(k));
  }

  /// P2：任意の正当な文字列は解析して符号化すると元に戻る。
  #[test]
  fn p2_text_round_trips(text in valid_ulid()) {
    let parsed = TaskUlid::parse(&text).expect("valid ULID");
    let encoded = TaskUlid::from_key(parsed.to_key());
    prop_assert_eq!(encoded.as_str(), text.as_str());
  }

  /// P3：`TaskKey` の順序と文字列の辞書順が一致する。
  #[test]
  fn p3_order_is_preserved(a in key(), b in key()) {
    prop_assert_eq!(a.cmp(&b), TaskUlid::from_key(a).as_str().cmp(TaskUlid::from_key(b).as_str()));
  }

  /// P4：バイト長が 26 以外なら、多バイト文字を含んでいても `Length` で拒否する。
  #[test]
  fn p4_wrong_length_is_rejected(text in "\\PC{0,64}") {
    prop_assume!(text.len() != 26);
    prop_assert_eq!(TaskUlid::parse(&text), Err(UlidError::Length { len: text.len() }));
  }

  /// P5：正当な文字列の 1 文字を字母外（`I` `L` `O` `U`・小文字・記号・制御文字）に替えると `InvalidChar`。
  /// 非 ASCII は 2 バイト文字で 2 文字分を置き換え、バイト長 26 を保つ。
  #[test]
  fn p5_foreign_character_is_rejected(
    text in valid_ulid(),
    index in 0_usize..25,
    ascii in prop_oneof![
      proptest::sample::select(vec!['I', 'L', 'O', 'U', '-', '_', ' ', '\u{0}', '~']),
      proptest::char::range('a', 'z'),
    ],
    wide in proptest::char::range('\u{80}', '\u{7ff}'),
    use_wide in any::<bool>(),
  ) {
    let mut chars: Vec<char> = text.chars().collect();
    if use_wide {
      chars.splice(index..index + 2, [wide]);
    } else {
      chars[index] = ascii;
    }
    let mutated: String = chars.into_iter().collect();
    prop_assert_eq!(mutated.len(), 26);
    prop_assert_eq!(TaskUlid::parse(&mutated), Err(UlidError::InvalidChar { index }));
  }

  /// P6：先頭文字が `[8-9A-Z]`（字母内）なら 128 bit 超として `Overflow`。
  #[test]
  fn p6_high_first_character_overflows(
    text in valid_ulid(),
    head in proptest::sample::select("89ABCDEFGHJKMNPQRSTVWXYZ".chars().collect::<Vec<_>>()),
  ) {
    let mutated = format!("{head}{}", &text[1..]);
    prop_assert_eq!(TaskUlid::parse(&mutated), Err(UlidError::Overflow));
  }

  /// P7：任意の Unicode 文字列で panic しない。
  #[test]
  fn p7_arbitrary_unicode_never_panics(text in "\\PC*", raw in proptest::collection::vec(any::<char>(), 0..40)) {
    let _ = TaskUlid::parse(&text);
    let _ = TaskUlid::parse(&raw.into_iter().collect::<String>());
  }

  /// P8：後退を含む任意の時刻列で、発行列は厳密に増加する（再開後も続く）。
  #[test]
  fn p8_generator_is_strictly_increasing(
    seed in any::<u64>(),
    times in proptest::collection::vec(0_u64..(1 << 48), 1..200),
    split in any::<prop::sample::Index>(),
  ) {
    let mut generator = MonotonicUlidGenerator::new(LcgEntropy(seed));
    let cut = split.index(times.len());
    let mut issued = Vec::new();
    for t in &times[..cut] {
      issued.push(generator.next(*t).expect("issue"));
    }
    if let Some(last) = issued.last() {
      generator = MonotonicUlidGenerator::resume_after(LcgEntropy(seed ^ 1), *last);
    }
    for t in &times[cut..] {
      issued.push(generator.next(*t).expect("issue"));
    }
    for pair in issued.windows(2) {
      prop_assert!(pair[0] < pair[1], "{:?} !< {:?}", pair[0], pair[1]);
    }
  }
}

#[test]
fn p8_random_overflow_and_timestamp_range_fail_first_without_advancing() {
  let mut generator = MonotonicUlidGenerator::new(SaturatedEntropy);
  let first = generator.next(5).expect("first");
  assert_eq!(generator.next(5), Err(UlidError::MonotonicOverflow));
  assert_eq!(generator.next(4), Err(UlidError::MonotonicOverflow));
  let later = generator.next(6).expect("next millisecond");
  assert!(first < later);
  assert_eq!(generator.next(1 << 48), Err(UlidError::TimestampOutOfRange));
}

/// P9：`tasks.task_key` に TEXT で保存して読み戻すと同じ値になり、DB 側の `CHECK` を通る。
/// 128 bit を超える文字列（先頭 `8` 以上）と長さ違いは `CHECK` が拒否する。
#[test]
fn p9_sqlite_text_round_trip_passes_check_constraints() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("ulid.db");
  drop(SqliteStore::open(&path, 1_000, "h").expect("schema"));
  let db = rusqlite::Connection::open(&path).expect("raw connection");
  db.execute("INSERT INTO repo_state (repo_id, repo_key, max_workers, paused) VALUES ('o/r', 1, 1, 0)", [])
    .expect("repo");
  let insert = |key: &str, order: i64| {
    db.execute(
      "INSERT INTO tasks (repo_id, task_key, task_order, state, priority_tier, excluded_locally, excluded_by_label,
         attempts) VALUES ('o/r', ?1, ?2, 'Queued', 3, 0, 0, 0)",
      rusqlite::params![key, order],
    )
  };
  let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(256));
  let order = std::cell::Cell::new(0_i64);
  runner
    .run(&key(), |k| {
      order.set(order.get() + 1);
      let order = order.get();
      let ulid = TaskUlid::from_key(k);
      insert(ulid.as_str(), order).map_err(|e| TestCaseError::fail(e.to_string()))?;
      let back: String = db
        .query_row("SELECT task_key FROM tasks WHERE task_order = ?1", [order], |row| row.get(0))
        .map_err(|e| TestCaseError::fail(e.to_string()))?;
      prop_assert_eq!(TaskUlid::parse(&back).map(|u| u.to_key()), Ok(k));
      Ok(())
    })
    .expect("P9");
  let overflow = insert("8ZZZZZZZZZZZZZZZZZZZZZZZZZ", 1_000_000).expect_err("128 bit overflow must fail CHECK");
  let short = insert("0000000000000000000000000", 1_000_001).expect_err("25 characters must fail CHECK");
  for error in [overflow, short] {
    assert!(error.to_string().contains("CHECK constraint failed"), "{error}");
  }
}

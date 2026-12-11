//! Merge Queue の脱落理由の文字列をドメインの `EjectionReason` へ写す（GraphQL と Webhook で共有する）。

use worksteal_domain::EjectionReason;

/// GitHub の脱落理由を写す。ASCII 小文字にし、`-` と空白を `_` にそろえてから照合する。
///
/// `merged`・`already_merged` は脱落ではないので `None` を返す（マージ側で扱う）。
/// `null`・`invalid_merge_commit`・未知の値はすべて `Some(Unknown)` に落とす。
pub fn map_ejection_reason(reason: Option<&str>) -> Option<EjectionReason> {
  let Some(raw) = reason else { return Some(EjectionReason::Unknown) };
  let normalized: String =
    raw.chars().map(|c| if c == '-' || c.is_whitespace() { '_' } else { c.to_ascii_lowercase() }).collect();
  match normalized.as_str() {
    | "merged" | "already_merged" => None,
    | "failed_checks" | "ci_failure" => Some(EjectionReason::CiFailed),
    | "merge_conflict" => Some(EjectionReason::MergeConflict),
    | "manual" => Some(EjectionReason::RemovedByUser),
    | "ci_timeout" | "timeout" => Some(EjectionReason::Timeout),
    | _ => Some(EjectionReason::Unknown),
  }
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;
  use worksteal_domain::EjectionReason;

  use super::map_ejection_reason;

  #[test]
  fn observed_reasons_map_to_their_variants() {
    let cases = [
      (Some("merged"), None),
      (Some("already_merged"), None),
      (Some("failed_checks"), Some(EjectionReason::CiFailed)),
      (Some("ci_failure"), Some(EjectionReason::CiFailed)),
      (Some("merge_conflict"), Some(EjectionReason::MergeConflict)),
      (Some("manual"), Some(EjectionReason::RemovedByUser)),
      (Some("ci_timeout"), Some(EjectionReason::Timeout)),
      (Some("timeout"), Some(EjectionReason::Timeout)),
      (Some("invalid_merge_commit"), Some(EjectionReason::Unknown)),
      (Some(""), Some(EjectionReason::Unknown)),
      (None, Some(EjectionReason::Unknown)),
    ];
    for (input, expected) in cases {
      assert_eq!(map_ejection_reason(input), expected, "{input:?}");
    }
  }

  #[test]
  fn case_hyphen_and_space_variants_are_normalized() {
    assert_eq!(map_ejection_reason(Some("FAILED-CHECKS")), Some(EjectionReason::CiFailed));
    assert_eq!(map_ejection_reason(Some("Merge Conflict")), Some(EjectionReason::MergeConflict));
    assert_eq!(map_ejection_reason(Some("Already-Merged")), None);
    assert_eq!(map_ejection_reason(Some("CI TIMEOUT")), Some(EjectionReason::Timeout));
  }

  proptest! {
    #[test]
    fn total_and_only_merged_words_are_not_ejections(raw in any::<String>()) {
      let mapped = map_ejection_reason(Some(&raw));
      let normalized: String =
        raw.chars().map(|c| if c == '-' || c.is_whitespace() { '_' } else { c.to_ascii_lowercase() }).collect();
      prop_assert_eq!(mapped.is_none(), normalized == "merged" || normalized == "already_merged");
    }
  }
}

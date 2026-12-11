//! Merge Queue の脱落理由の文字列をドメインの `EjectionReason` へ写す（GraphQL と Webhook で共有する）。

use worksteal_domain::EjectionReason;

/// 脱落と確認済みの語彙（正規化後）と写し先。`invalid_merge_commit` は確認済みだが対応する種別がない。
const CONFIRMED_EJECTIONS: [(&str, EjectionReason); 7] = [
  ("failed_checks", EjectionReason::CiFailed),
  ("ci_failure", EjectionReason::CiFailed),
  ("merge_conflict", EjectionReason::MergeConflict),
  ("manual", EjectionReason::RemovedByUser),
  ("ci_timeout", EjectionReason::Timeout),
  ("timeout", EjectionReason::Timeout),
  ("invalid_merge_commit", EjectionReason::Unknown),
];

/// ASCII 小文字にし、`-` と空白を `_` にそろえる。
fn normalize(raw: &str) -> String {
  raw.chars().map(|c| if c == '-' || c.is_whitespace() { '_' } else { c.to_ascii_lowercase() }).collect()
}

fn confirmed_ejection(normalized: &str) -> Option<EjectionReason> {
  CONFIRMED_EJECTIONS.iter().find(|(word, _)| *word == normalized).map(|(_, reason)| *reason)
}

/// GraphQL の `RemovedFromMergeQueueEvent.reason` を写す（語彙を実データで観測済みの経路）。
///
/// `merged`・`already_merged` は脱落ではないので `None` を返す（マージ側で扱う）。
/// `null` と未知の値は `Some(Unknown)` に落とす。
pub fn map_ejection_reason(reason: Option<&str>) -> Option<EjectionReason> {
  let Some(raw) = reason else { return Some(EjectionReason::Unknown) };
  let normalized = normalize(raw);
  match normalized.as_str() {
    | "merged" | "already_merged" => None,
    | word => Some(confirmed_ejection(word).unwrap_or(EjectionReason::Unknown)),
  }
}

/// Webhook `pull_request.dequeued` の `reason` を写す（語彙が公開されていない経路）。
///
/// 脱落と確認済みの語彙だけを `Some` にする。欠落・`null`・`merged` 系・未知の値は `None` で、呼び出し側は
/// 脱落と断定せず GraphQL ポーリングで状態を確かめる（マージによる取り出しを脱落と誤認しないため）。
pub fn map_webhook_ejection_reason(reason: Option<&str>) -> Option<EjectionReason> {
  confirmed_ejection(&normalize(reason?))
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;
  use worksteal_domain::EjectionReason;

  use super::{map_ejection_reason, map_webhook_ejection_reason, normalize};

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
  fn webhook_reasons_fall_back_to_reconcile_unless_confirmed() {
    assert_eq!(map_webhook_ejection_reason(Some("FAILED_CHECKS")), Some(EjectionReason::CiFailed));
    assert_eq!(map_webhook_ejection_reason(Some("invalid_merge_commit")), Some(EjectionReason::Unknown));
    for unconfirmed in [None, Some("merged"), Some("already_merged"), Some("MERGE"), Some("MERGED_BY_QUEUE"), Some("")]
    {
      assert_eq!(map_webhook_ejection_reason(unconfirmed), None, "{unconfirmed:?}");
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
      let normalized = normalize(&raw);
      prop_assert_eq!(mapped.is_none(), normalized == "merged" || normalized == "already_merged");
    }

    #[test]
    fn webhook_reasons_eject_only_when_confirmed(raw in any::<String>()) {
      let strict = map_webhook_ejection_reason(Some(&raw));
      if let Some(reason) = strict {
        prop_assert_eq!(map_ejection_reason(Some(&raw)), Some(reason), "the strict map agrees with the observed one");
      }
      let confirmed = ["failed_checks", "ci_failure", "merge_conflict", "manual", "ci_timeout", "timeout", "invalid_merge_commit"];
      prop_assert_eq!(strict.is_some(), confirmed.contains(&normalize(&raw).as_str()));
    }
  }
}

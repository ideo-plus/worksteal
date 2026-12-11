//! 1 つの接続（`issues`・`blockedBy` など）をページで集めるときの件数照合。

use crate::{PortError, PortErrorKind};

/// 1 接続のページ集めの台帳。
///
/// どのページの `totalCount` も最初のページと同じで、集めた要素数（`null` の要素は数えない）が
/// `totalCount` と一致したときだけ完全な観測とする。どれかが崩れたら観測全体を捨てるための
/// `PortError`（`Unavailable`、`incomplete_pagination:<接続名>`）を返す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaginationLedger {
  connection: &'static str,
  total_count: Option<u64>,
  collected: u64,
}

impl PaginationLedger {
  /// `connection` の台帳を作る。
  pub const fn new(connection: &'static str) -> Self {
    Self { connection, total_count: None, collected: 0 }
  }

  /// 1 ページ分を記録する。`present` は `null` でなかった要素の数。
  pub fn record_page(&mut self, total_count: u64, present: usize) -> Result<(), PortError> {
    match self.total_count {
      | Some(first) if first != total_count => return Err(self.incomplete()),
      | Some(_) => {},
      | None => self.total_count = Some(total_count),
    }
    self.collected = self.collected.saturating_add(u64::try_from(present).unwrap_or(u64::MAX));
    Ok(())
  }

  /// ページを集め終えたときの照合。
  pub fn finish(&self) -> Result<(), PortError> {
    match self.total_count {
      | Some(total) if total == self.collected => Ok(()),
      | _ => Err(self.incomplete()),
    }
  }

  /// ページ数の上限に達したなど、集めきれなかったときの失敗。
  pub fn incomplete(&self) -> PortError {
    PortError::new(PortErrorKind::Unavailable, &format!("incomplete_pagination:{}", self.connection))
  }
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::PaginationLedger;
  use crate::PortErrorKind;

  #[test]
  fn matching_pages_complete() {
    let mut ledger = PaginationLedger::new("issues");
    ledger.record_page(150, 100).expect("first");
    ledger.record_page(150, 50).expect("second");
    assert!(ledger.finish().is_ok());
  }

  #[test]
  fn empty_connection_completes() {
    let mut ledger = PaginationLedger::new("labels");
    ledger.record_page(0, 0).expect("empty");
    assert!(ledger.finish().is_ok());
  }

  #[test]
  fn changed_total_or_missing_elements_discard_the_observation() {
    let mut ledger = PaginationLedger::new("issues");
    ledger.record_page(150, 100).expect("first");
    let changed = ledger.record_page(151, 51).expect_err("total changed");
    assert_eq!(changed.kind(), PortErrorKind::Unavailable);
    assert_eq!(changed.detail(), "incomplete_pagination:issues");

    let mut with_null = PaginationLedger::new("blockedBy");
    with_null.record_page(3, 2).expect("page with one null element");
    assert_eq!(with_null.finish().expect_err("null").detail(), "incomplete_pagination:blockedBy");
  }

  #[test]
  fn nothing_recorded_is_incomplete() {
    assert!(PaginationLedger::new("issues").finish().is_err());
  }

  proptest! {
    #[test]
    fn complete_iff_counts_agree(total in 0u64..500, pages in proptest::collection::vec(0usize..120, 1..6)) {
      let mut ledger = PaginationLedger::new("issues");
      for present in &pages {
        ledger.record_page(total, *present).expect("same total");
      }
      let sum: u64 = pages.iter().map(|p| *p as u64).sum();
      prop_assert_eq!(ledger.finish().is_ok(), sum == total);
    }
  }
}

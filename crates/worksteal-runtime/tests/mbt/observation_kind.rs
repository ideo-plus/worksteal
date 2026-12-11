//! Quint の `ObservationKind`。

/// GitHub の観測の 4 種。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObservationKind {
  /// `ObsPrOpen`。
  Open,
  /// `ObsPrInMergeQueue`。
  InMergeQueue,
  /// `ObsPrDroppedFromMq`。
  DroppedFromMq,
  /// `ObsPrMerged`。
  Merged,
}

impl ObservationKind {
  /// 列挙子名から。
  pub fn parse(tag: &str) -> Result<Self, String> {
    Ok(match tag {
      | "ObsPrOpen" => Self::Open,
      | "ObsPrInMergeQueue" => Self::InMergeQueue,
      | "ObsPrDroppedFromMq" => Self::DroppedFromMq,
      | "ObsPrMerged" => Self::Merged,
      | other => return Err(format!("unknown ObservationKind {other}")),
    })
  }
}

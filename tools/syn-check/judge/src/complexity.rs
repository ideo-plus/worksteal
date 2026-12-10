//! Pure complexity threshold judgment for McCabe cyclomatic and Sonar cognitive complexity.

/// Upper bounds for function complexity metrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComplexityThresholds {
  /// Maximum allowed McCabe cyclomatic complexity.
  pub max_cyclomatic: u32,
  /// Maximum allowed Sonar cognitive complexity.
  pub max_cognitive: u32,
}

/// Verdict returned by `judge_complexity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComplexityStatus {
  /// Both metrics are within limits.
  Ok,
  /// Only McCabe cyclomatic complexity exceeded its limit.
  CyclomaticExceeded,
  /// Only Sonar cognitive complexity exceeded its limit.
  CognitiveExceeded,
  /// Both metrics exceeded their limits.
  BothExceeded,
}

/// Evaluates measured complexity against `thresholds`.
pub const fn judge_complexity(cyclomatic: u32, cognitive: u32, thresholds: ComplexityThresholds) -> ComplexityStatus {
  let cyc_over = cyclomatic > thresholds.max_cyclomatic;
  let cog_over = cognitive > thresholds.max_cognitive;
  match (cyc_over, cog_over) {
    | (false, false) => ComplexityStatus::Ok,
    | (true, false) => ComplexityStatus::CyclomaticExceeded,
    | (false, true) => ComplexityStatus::CognitiveExceeded,
    | (true, true) => ComplexityStatus::BothExceeded,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn complexity_thresholds_classify_all_quadrants() {
    let lim = ComplexityThresholds { max_cyclomatic: 10, max_cognitive: 15 };
    assert_eq!(judge_complexity(10, 15, lim), ComplexityStatus::Ok);
    assert_eq!(judge_complexity(11, 15, lim), ComplexityStatus::CyclomaticExceeded);
    assert_eq!(judge_complexity(10, 16, lim), ComplexityStatus::CognitiveExceeded);
    assert_eq!(judge_complexity(11, 16, lim), ComplexityStatus::BothExceeded);
  }
}

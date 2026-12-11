//! リポジトリごとのラベルの解釈（`bug` 優先・除外）。

use crate::PrioritySettings;

/// GitHub ラベルから `is_bug` と `excluded_by_label` を導く。照合は ASCII 大文字小文字を区別しない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelPolicy {
  bug_first: Vec<String>,
  exclude: Vec<String>,
}

impl LabelPolicy {
  /// ラベルの並びから作る。
  pub const fn new(bug_first: Vec<String>, exclude: Vec<String>) -> Self {
    Self { bug_first, exclude }
  }

  /// 検証済み設定の `priority` 節から作る。
  pub fn from_settings(settings: &PrioritySettings) -> Self {
    Self::new(settings.bug_first_labels.clone(), settings.exclude_labels.clone())
  }

  /// `labels` のどれかが `bug_first` に一致するか。
  pub fn is_bug<S: AsRef<str>>(&self, labels: &[S]) -> bool {
    any_match(&self.bug_first, labels)
  }

  /// `labels` のどれかが `exclude` に一致するか。
  pub fn is_excluded<S: AsRef<str>>(&self, labels: &[S]) -> bool {
    any_match(&self.exclude, labels)
  }
}

fn any_match<S: AsRef<str>>(wanted: &[String], labels: &[S]) -> bool {
  labels.iter().any(|label| wanted.iter().any(|w| w.eq_ignore_ascii_case(label.as_ref())))
}

#[cfg(test)]
mod tests {
  use super::LabelPolicy;

  fn policy() -> LabelPolicy {
    LabelPolicy::new(vec!["bug".into(), "Regression".into()], vec!["worksteal:exclude".into()])
  }

  #[test]
  fn ascii_case_is_ignored() {
    assert!(policy().is_bug(&["BUG"]));
    assert!(policy().is_bug(&["docs", "regression"]));
    assert!(!policy().is_bug(&["bugfix", "docs"]));
    assert!(policy().is_excluded(&["WorkSteal:Exclude"]));
    assert!(!policy().is_excluded::<&str>(&[]));
  }

  #[test]
  fn non_ascii_case_is_not_folded() {
    let policy = LabelPolicy::new(vec!["ÄRGER".into()], Vec::new());
    assert!(policy.is_bug(&["ÄRGER"]));
    assert!(!policy.is_bug(&["äRGER"]));
  }
}

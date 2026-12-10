//! `repositories[].priority` 節の検証済み設定。

use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["bug_first_labels", "severity_labels", "exclude_labels"];

/// GitHub ラベルから優先度・除外を導く対応表。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PrioritySettings {
  /// `BugFirst` とするラベル。
  pub bug_first_labels: Vec<String>,
  /// 重大度を示すラベル。
  pub severity_labels: Vec<String>,
  /// 割当から除外するラベル。
  pub exclude_labels: Vec<String>,
}

impl PrioritySettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>) -> Option<Self> {
    let section = repo.section(ctx, "priority", KEYS);
    let bug_first = section.text_list(ctx, "bug_first_labels", Some(&["bug", "bug-first", "regression"]), 0);
    let severity = section.text_list(ctx, "severity_labels", Some(&["severity:critical", "severity:high"]), 0);
    let exclude = section.text_list(ctx, "exclude_labels", Some(&["worksteal:exclude", "blocked:human"]), 0);
    Some(Self { bug_first_labels: bug_first?, severity_labels: severity?, exclude_labels: exclude? })
  }
}

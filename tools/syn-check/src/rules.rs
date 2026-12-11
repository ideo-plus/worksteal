//! Rule dispatcher combining `fraktor-rs` 11 structural rules and `worksteal` `WS-LINT-*` rules.

mod boundary;
pub mod core_confinement;
mod layout;
mod style;
mod worksteal;

use crate::model::Violation;

/// Runs all enabled `syn-check` rules on a parsed Rust source file.
///
/// Suppression comments such as `// syn-check: allow` are intentionally unsupported.
pub fn run_all_rules(file_path: &str, syntax: &syn::File) -> Vec<Violation> {
  let mut violations = Vec::new();
  layout::check_layout_rules(file_path, syntax, &mut violations);
  style::check_style_rules(file_path, syntax, &mut violations);
  boundary::check_boundary_rules(file_path, syntax, &mut violations);
  worksteal::check_worksteal_rules(file_path, syntax, &mut violations);
  core_confinement::check_core_confinement(file_path, syntax, &mut violations);
  violations.sort_by(|a, b| {
    a.file
      .cmp(&b.file)
      .then_with(|| a.line.cmp(&b.line))
      .then_with(|| a.rule.cmp(&b.rule))
      .then_with(|| a.message.cmp(&b.message))
  });
  violations.dedup();
  violations
}

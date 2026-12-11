//! Standalone `syn` AST linter for `worksteal`.
//!
//! Parses Rust source files without invoking `rustc`, evaluates all 11 `fraktor-rs`
//! structural rules plus `worksteal` `WS-LINT-*` rules, and computes McCabe cyclomatic
//! and Sonar cognitive complexity metrics.

#![forbid(unsafe_code)]

pub mod metrics;
pub mod model;
pub mod rules;

use std::fs;
use std::path::{Path, PathBuf};

use crate::metrics::{DEFAULT_COMPLEXITY_THRESHOLDS, check_complexity_violations, compute_file_metrics};
use crate::model::{CheckReport, ParseFailure, is_test_file_path};
use crate::rules::run_all_rules;

/// Checks a single in-memory Rust source snippet under a virtual `file_path`.
pub fn check_source(file_path: &str, source: &str) -> CheckReport {
  match syn::parse_file(source) {
    | Ok(syntax) => {
      let mut violations = run_all_rules(file_path, &syntax);
      let file_metrics = compute_file_metrics(file_path, &syntax);
      if !is_test_file_path(file_path) {
        check_complexity_violations(&file_metrics, DEFAULT_COMPLEXITY_THRESHOLDS, &mut violations);
      }
      CheckReport { files_checked: 1, violations, parse_failures: Vec::new(), metrics: vec![file_metrics] }
    },
    | Err(err) => CheckReport {
      files_checked: 1,
      violations: Vec::new(),
      parse_failures: vec![ParseFailure { file: file_path.to_string(), message: err.to_string() }],
      metrics: Vec::new(),
    },
  }
}

/// Recursively collects `.rs` files under `targets` and runs all rules and metrics, reporting each file relative to
/// the current directory (the repository root when run as `scripts/check_pr.sh` does).
pub fn check_paths(targets: &[PathBuf]) -> CheckReport {
  check_paths_from(&std::env::current_dir().unwrap_or_default(), targets)
}

/// Like [`check_paths`], with `root` as the directory that rules see paths relative to. An absolute target under
/// `root` is checked as its `root`-relative form, so `/repo/crates/…` and `crates/…` get the same verdict. A path
/// outside `root` is checked as given.
pub fn check_paths_from(root: &Path, targets: &[PathBuf]) -> CheckReport {
  let mut rs_files = Vec::new();
  let mut parse_failures = Vec::new();

  for target in targets {
    if let Err(err) = collect_rs_files(target, &mut rs_files) {
      parse_failures.push(ParseFailure { file: target.display().to_string(), message: err.to_string() });
    }
  }
  rs_files.sort();

  let mut violations = Vec::new();
  let mut metrics = Vec::new();
  for path in &rs_files {
    let display = display_path(root, path);
    match fs::read_to_string(path) {
      | Ok(content) => {
        let single = check_source(&display, &content);
        violations.extend(single.violations);
        parse_failures.extend(single.parse_failures);
        metrics.extend(single.metrics);
      },
      | Err(err) => {
        parse_failures.push(ParseFailure { file: display, message: err.to_string() });
      },
    }
  }

  CheckReport { files_checked: rs_files.len(), violations, parse_failures, metrics }
}

fn display_path(root: &Path, path: &Path) -> String {
  let canonical = || Some((fs::canonicalize(root).ok()?, fs::canonicalize(path).ok()?));
  let relative = match path.strip_prefix(root) {
    | Ok(relative) => relative.to_path_buf(),
    | Err(_) if path.is_absolute() => canonical()
      .and_then(|(root, path)| path.strip_prefix(&root).ok().map(Path::to_path_buf))
      .unwrap_or_else(|| path.to_path_buf()),
    | Err(_) => path.to_path_buf(),
  };
  relative.to_string_lossy().replace('\\', "/")
}

fn collect_rs_files(path: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
  if path.is_file() {
    if path.extension().and_then(|e| e.to_str()) == Some("rs") {
      out.push(path.to_path_buf());
    }
    return Ok(());
  }
  for entry in fs::read_dir(path)? {
    let entry = entry?;
    let child = entry.path();
    if child.is_dir() {
      let name = child.file_name().and_then(|n| n.to_str()).unwrap_or("");
      if name == "target" || name == ".git" || name == "node_modules" {
        continue;
      }
      collect_rs_files(&child, out)?;
    } else if child.extension().and_then(|e| e.to_str()) == Some("rs") {
      out.push(child);
    }
  }
  Ok(())
}

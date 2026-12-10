//! Data structures for `syn-check` analysis results and JSON reporting.

use serde::Serialize;
use syn_check_judge::layer_boundary::CrateLayer;

/// A single rule violation detected by `syn-check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Violation {
  /// Relative or normalized path to the offending file.
  pub file: String,
  /// 1-based line number of the offending construct.
  pub line: usize,
  /// Stable rule identifier (e.g. `mod_file`, `WS-LINT-001`).
  pub rule: String,
  /// Human-readable explanation of the violation.
  pub message: String,
}

/// Failure to read or parse a Rust source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParseFailure {
  /// File path that failed to parse.
  pub file: String,
  /// Error message from I/O or `syn`.
  pub message: String,
}

/// Complexity metrics for a single function or method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FunctionMetrics {
  /// Function or method name.
  pub name: String,
  /// 1-based starting line number.
  pub line: usize,
  /// McCabe cyclomatic complexity (minimum 1).
  pub cyclomatic: u32,
  /// Sonar-style cognitive complexity (minimum 0).
  pub cognitive: u32,
}

/// Aggregated complexity metrics for a single source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileMetrics {
  /// File path.
  pub file: String,
  /// Maximum McCabe cyclomatic complexity across functions in this file.
  pub max_cyclomatic: u32,
  /// Maximum Sonar cognitive complexity across functions in this file.
  pub max_cognitive: u32,
  /// Per-function complexity breakdown.
  pub functions: Vec<FunctionMetrics>,
}

/// Complete report produced by `syn-check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckReport {
  /// Number of Rust source files inspected.
  pub files_checked: usize,
  /// All rule violations found.
  pub violations: Vec<Violation>,
  /// All read/parse failures encountered.
  pub parse_failures: Vec<ParseFailure>,
  /// Per-file complexity metrics.
  pub metrics: Vec<FileMetrics>,
}

impl CheckReport {
  /// Returns `true` when there are no violations and no parse failures.
  pub fn is_clean(&self) -> bool {
    self.violations.is_empty() && self.parse_failures.is_empty()
  }
}

/// Infers the `CrateLayer` from a normalized file path.
pub fn infer_layer(path: &str) -> CrateLayer {
  let normalized = path.replace('\\', "/");
  if normalized.contains("worksteal-domain/") || normalized.starts_with("worksteal-domain/") {
    CrateLayer::Domain
  } else if normalized.contains("worksteal-runtime/") || normalized.starts_with("worksteal-runtime/") {
    CrateLayer::Runtime
  } else if normalized.contains("worksteal-cli/") || normalized.starts_with("worksteal-cli/") {
    CrateLayer::Cli
  } else {
    CrateLayer::Other
  }
}

/// Returns `true` if the path belongs to an integration test file under `tests/`.
pub fn is_test_file_path(path: &str) -> bool {
  let normalized = path.replace('\\', "/");
  normalized.starts_with("tests/")
    || normalized.contains("/tests/")
    || normalized.ends_with("_tests.rs")
    || normalized.ends_with("/tests.rs")
    || normalized == "tests.rs"
}

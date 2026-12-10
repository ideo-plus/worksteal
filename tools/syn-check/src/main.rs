//! CLI entrypoint for `syn-check`.

#![forbid(unsafe_code)]

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use syn_check::check_paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
  Text,
  Json,
}

fn main() -> ExitCode {
  let mut format = OutputFormat::Text;
  let mut targets: Vec<PathBuf> = Vec::new();

  let mut args = env::args().skip(1);
  while let Some(arg) = args.next() {
    match arg.as_str() {
      | "--format" => match args.next().as_deref() {
        | Some("json") => format = OutputFormat::Json,
        | Some("text") => format = OutputFormat::Text,
        | other => {
          let mut stderr = io::stderr().lock();
          let _ = writeln!(stderr, "syn-check: unsupported --format value: {:?}", other);
          return ExitCode::from(2);
        },
      },
      | "--help" | "-h" => {
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "Usage: syn-check [--format text|json] <path>...");
        return ExitCode::SUCCESS;
      },
      | path_arg => targets.push(PathBuf::from(path_arg)),
    }
  }

  if targets.is_empty() {
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "syn-check: at least one target path is required");
    return ExitCode::from(2);
  }

  let report = check_paths(&targets);
  let mut stdout = io::stdout().lock();

  match format {
    | OutputFormat::Json => {
      if let Ok(rendered) = serde_json::to_string_pretty(&report) {
        let _ = writeln!(stdout, "{rendered}");
      } else {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "syn-check: failed to serialize JSON report");
        return ExitCode::from(2);
      }
    },
    | OutputFormat::Text => {
      for fail in &report.parse_failures {
        let _ = writeln!(stdout, "PARSE ERROR {}: {}", fail.file, fail.message);
      }
      for v in &report.violations {
        let _ = writeln!(stdout, "{}:{}: [{}] {}", v.file, v.line, v.rule, v.message);
      }
      if report.is_clean() {
        let _ = writeln!(stdout, "syn-check: {} files checked, 0 violations", report.files_checked);
      }
    },
  }

  if report.is_clean() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

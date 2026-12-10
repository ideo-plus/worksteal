//! Binary entrypoint for `worksteal-cli`.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

use std::io::{self, Write};
use std::process::ExitCode;

use worksteal_cli::CliApp;

fn main() -> ExitCode {
  let Ok(app) = CliApp::initialize() else {
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "worksteal: failed to initialize runtime bootstrap");
    return ExitCode::FAILURE;
  };
  let mut stdout = io::stdout().lock();
  if app.write_status(&mut stdout).is_err() {
    return ExitCode::FAILURE;
  }
  ExitCode::SUCCESS
}

//! CLI application runner writing output through an explicit `Write` sink.

use std::io::{self, Write};

use worksteal_domain::DomainError;
use worksteal_runtime::RuntimeBootstrap;

/// Minimal CLI runner for `worksteal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliApp {
  bootstrap: RuntimeBootstrap,
}

impl CliApp {
  /// Initializes the CLI runner with default bootstrap identifiers.
  pub fn initialize() -> Result<Self, DomainError> {
    let bootstrap = RuntimeBootstrap::new(1, 1)?;
    Ok(Self { bootstrap })
  }

  /// Writes a status line to the provided writer without using `println!`.
  pub fn write_status<W: Write>(self, writer: &mut W) -> io::Result<()> {
    writeln!(
      writer,
      "worksteal ready (repo_key={}, epoch={})",
      self.bootstrap.repo_key().get(),
      self.bootstrap.initial_epoch().get()
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cli_app_writes_status_line() {
    let app = CliApp::initialize().expect("cli app initializes");
    let mut output = Vec::new();
    app.write_status(&mut output).expect("write status");
    let rendered = String::from_utf8(output).expect("utf8 output");
    assert_eq!(rendered, "worksteal ready (repo_key=1, epoch=1)\n");
  }
}

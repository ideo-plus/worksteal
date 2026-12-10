//! Command-line interface library for `worksteal`.
//!
//! All user-facing output is written through an explicit `std::io::Write` sink so that
//! `clippy::print_stdout` remains strictly denied without any `#[allow(...)]` attributes.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

mod cli_app;

pub use cli_app::CliApp;

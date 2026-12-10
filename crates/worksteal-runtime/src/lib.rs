//! Imperative shell runtime for `worksteal`.
//!
//! Coordinates configuration loading, persistence, external ports, and the single event loop
//! while delegating all pure scheduling decisions to `worksteal-domain`.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

mod runtime_bootstrap;

pub use runtime_bootstrap::RuntimeBootstrap;

//! Pure functional core for `worksteal`.
//!
//! This crate is `#![no_std]`, forbids `unsafe`, and avoids strings, floating-point types,
//! interior mutability, and iterator combinators so that Charon/Aeneas can extract it cleanly
//! to Lean 4.

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

mod domain_error;
mod fencing_epoch;
mod repo_key;
mod task_key;

pub use domain_error::DomainError;
pub use fencing_epoch::FencingEpoch;
pub use repo_key::RepoKey;
pub use task_key::TaskKey;

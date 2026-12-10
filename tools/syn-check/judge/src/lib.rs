//! Pure judgment kernel for `syn-check`.
//!
//! Designed without I/O, `unsafe`, strings, traits, closures, or iterator combinators
//! so that Charon/Aeneas can translate every decision function to Lean 4 in Phase 2c.

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

pub mod complexity;
pub mod domain_policy;
pub mod layer_boundary;
pub mod lock_callback;

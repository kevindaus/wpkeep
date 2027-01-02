//! The part of WPKeep that decides what may happen and in what order.
//!
//! This crate must not depend on any other WPKeep crate, on Tauri, or on a
//! protocol or storage library. `tests/boundaries.rs` checks that.

pub mod connections;
pub mod contracts;
pub mod health;
pub mod operations;

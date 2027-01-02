//! What the reads a host command waits on cost over a host's history, and that each still
//! gives the answer a read of every stream gives.
//!
//! The journeys hold the answers; `budgets.rs` keeps the timings and the bytes for the
//! budgets beside this file and holds no figure to a threshold. Everything reads through the
//! release programs, except where the journey is about one process asked again after another
//! wrote: that process is the test's own.
#![cfg(target_os = "linux")]

mod addresses;
mod budgets;
#[path = "../e2e/decisions_support.rs"]
mod decisions_support;
mod generator;
mod held;
mod holders;
mod landings;
mod older_release;
mod opens;
mod recoverable;
mod status;
mod support;

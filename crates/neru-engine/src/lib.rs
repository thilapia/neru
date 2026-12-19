//! # Neru Engine
//!
//! This crate contains the implementation of the runtime agnostic storage engine.
//!
//! It is built to be able to run either embedded in-process, a server (either sync and async), or
//! anything that supports `std::thread`!
//!
//! The design around this crate is to allow multiple architectures to be able to run Neru with the
//! best available hardware-acceleration Rust stable can provide. That is `AVX512` and `NEON` for
//! x86_64 and aarch64 respectively.
//!
//! It is also designed around zero-copy and minimal heap allocations possible, every heap
//! allocation is accounted for, and minimal usage of atomics and locks that would cause major
//! contentions.
//!
//! Some synchronization is inevitably needed and these, as heap allocations, are all accounted for
//! and kept marked as a attention point.
//!
//! ## Features
//!
//! | Cargo feature | Target   | Intended behavior                      |
//! | ------------- | -------- | -------------------------------------- |
//! | `default`     | All      | Enables no optional features.          |
//! | `avx512`      | x86_64   | Enables AVX-512 hardware acceleration. |
//! | `neon`        | aarch64  | Enables NEON hardware acceleration.    |

mod mutation;
mod record;

pub use mutation::{
    Action, DeadlineCondition, Effect, Expiry, Guard, Outcome, PutExpiry, UnchangedReason,
};
pub use record::{Edit, KeyRef, Meta, RecordRef, Revision};

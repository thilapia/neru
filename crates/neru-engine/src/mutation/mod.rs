//! Defines the conditions, actions and outcomes of record mutations.

mod action;
mod expiry;
mod guard;

pub use action::Action;
pub use expiry::{DeadlineCondition, Expiry, PutExpiry};
pub use guard::Guard;

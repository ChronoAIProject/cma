//! HTTP transport, address checks and request budgets.

pub mod address;
pub mod anonymous;
pub mod client_network;
pub mod concurrency;
pub mod lease;
pub mod outgoing;
pub mod retained;
pub mod serving;
pub mod stage;

mod rules;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

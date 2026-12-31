//! HTTP transport, address checks and request budgets.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod address;
pub mod anonymous;
pub mod client_network;
pub mod concurrency;
mod concurrency_limit;
pub mod cooldown;
pub mod headers;
pub mod keyed;
pub mod lease;
pub mod outgoing;
pub mod retained;
pub mod serving;
pub mod stage;
pub mod window;

mod rules;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

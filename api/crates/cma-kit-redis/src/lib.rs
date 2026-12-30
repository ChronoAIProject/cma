//! Bounded, best-effort wake notifications.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod breaker;
pub mod config;
pub mod keyspace;
mod transport;
pub mod wake;

pub use keyspace::AddressPart;
pub use transport::{WakeConfig, WakeConfigError, WakeDriver, WakePublisher};
pub use wake::WakeEvent;

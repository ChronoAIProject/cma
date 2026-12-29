//! Agent Manager's MCP capability routes, A2A discovery, and PTY refusal.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(not(test))]
mod request_rules;

#[cfg(verus_keep_ghost)]
pub use request_rules::*;

#[cfg(not(any(test, verus_keep_ghost)))]
use cma_api_rest::{conversation, rest, AuthenticatedCaller, InterfaceProfile, Operation};

#[cfg(not(any(test, verus_keep_ghost)))]
pub mod a2a;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod mcp;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod pty;

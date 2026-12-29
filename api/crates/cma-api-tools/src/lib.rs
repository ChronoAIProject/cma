//! Agent Manager's MCP capability routes, A2A discovery, and PTY refusal.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

use cma_api_rest::{conversation, rest, AuthenticatedCaller, InterfaceProfile, Operation};

pub mod a2a;
pub mod mcp;
pub mod pty;
#[doc(hidden)]
pub mod request_rules;

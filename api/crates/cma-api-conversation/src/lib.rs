//! Agent Manager's AG-UI, Agent events and Responses projections.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(not(test))]
mod decimal_cursor;
#[cfg(not(test))]
mod replay_rules;

#[cfg(verus_keep_ghost)]
pub use decimal_cursor::*;
#[cfg(verus_keep_ghost)]
pub use replay_rules::*;

#[cfg(not(any(test, verus_keep_ghost)))]
use cma_api_rest::{
    agent_page, auth, conversation, durable_recovery, model_budget_problem, model_funding_problem,
    previous_conflict, request_custody, request_preferences, rest, stream_telemetry,
    tool_exit_codes, AgentConversationState, AuthenticatedCaller, AuthenticatedResourceCaller,
    DelegatedCredential, InterfaceProfile, Operation, ResponseBinding,
};

#[cfg(not(any(test, verus_keep_ghost)))]
pub mod agent_v2;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod agui;
#[cfg(not(any(test, verus_keep_ghost)))]
pub mod responses;

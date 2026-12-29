//! Public-boundary foundations retained while the resource APIs are rebuilt.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[path = "../../cma-api-tools/src/a2a/mod.rs"]
pub mod a2a;
#[cfg(not(test))]
pub use cma_api_rest::agent_page;
#[cfg(test)]
#[path = "../../cma-api-rest/src/agent_page.rs"]
pub mod agent_page;
#[path = "../../cma-api-conversation/src/agent_v2/mod.rs"]
pub mod agent_v2;
#[path = "../../cma-api-conversation/src/decimal_cursor.rs"]
mod decimal_cursor;
#[path = "../../cma-api-conversation/src/replay_rules.rs"]
mod replay_rules;
#[path = "../../cma-api-conversation/src/agui/mod.rs"]
pub mod agui;
#[cfg(not(test))]
pub use cma_api_rest::auth;
#[cfg(test)]
#[path = "../../cma-api-rest/src/auth.rs"]
pub mod auth;
#[cfg(not(test))]
use cma_api_rest::conversation;
#[cfg(test)]
#[path = "../../cma-api-rest/src/conversation.rs"]
mod conversation;
#[cfg(not(test))]
pub use cma_api_rest::desktop_telemetry;
#[cfg(test)]
#[path = "../../cma-api-rest/src/rest/desktop_telemetry.rs"]
pub mod desktop_telemetry;
#[cfg(not(test))]
use cma_api_rest::durable_recovery;
#[cfg(test)]
#[path = "../../cma-api-rest/src/durable_recovery.rs"]
mod durable_recovery;
#[path = "../../cma-api-tools/src/request_rules.rs"]
mod request_rules;
#[path = "../../cma-api-tools/src/mcp/mod.rs"]
pub mod mcp;
#[cfg(not(test))]
use cma_api_rest::model_budget_problem;
#[cfg(test)]
#[path = "../../cma-api-rest/src/model_budget_problem.rs"]
mod model_budget_problem;
#[cfg(not(test))]
use cma_api_rest::model_funding_problem;
#[cfg(test)]
#[path = "../../cma-api-rest/src/model_funding_problem.rs"]
mod model_funding_problem;
#[path = "../../cma-api-tools/src/pty/mod.rs"]
pub mod pty;
#[cfg(not(test))]
pub use cma_api_rest::request_custody;
#[cfg(test)]
#[path = "../../cma-api-rest/src/request_custody.rs"]
pub mod request_custody;
#[cfg(not(test))]
use cma_api_rest::resource_auth;
#[cfg(test)]
#[path = "../../cma-api-rest/src/resource_auth.rs"]
mod resource_auth;
#[path = "../../cma-api-conversation/src/responses/mod.rs"]
pub mod responses;
#[cfg(not(test))]
pub mod rest;
#[cfg(test)]
#[path = "../../cma-api-rest/src/rest/mod.rs"]
pub mod rest;
#[cfg(not(test))]
pub use cma_api_rest::stream_telemetry;
#[cfg(test)]
#[path = "../../cma-api-rest/src/stream_telemetry.rs"]
pub mod stream_telemetry;
#[cfg(not(test))]
pub use cma_api_rest::tickets;
#[cfg(test)]
#[path = "../../cma-api-rest/src/tickets.rs"]
pub mod tickets;

pub use auth::{AuthMethod, AuthenticatedCaller, AuthenticatedSubject, DelegatedCredential};
pub use conversation::AgentConversationState;
pub use resource_auth::AuthenticatedResourceCaller;
pub use tickets::{
    AttachmentClaim, AttachmentTickets, IssuedTicket, MemoryTicketStore, RedeemedTicket,
    StoredTicket, TicketId, TicketStore,
};

pub use cma_api_rest::{InterfaceProfile, Operation};

#[cfg(test)]
#[path = "../../cma-api-rest/src/observation_test_support.rs"]
mod observation_test_support;

#[cfg(test)]
#[path = "../../cma-api-rest/src/model_funding_problem_tests.rs"]
mod model_funding_problem_tests;

use cma_api_rest::{previous_conflict, request_preferences};

#[cfg(test)]
use cma_api_rest::{key_allowed, operator_key_valid, page_limit, IdempotencyProblem};

//! Public-boundary foundations retained while the resource APIs are rebuilt.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(not(test))]
pub use cma_api_tools::a2a;
#[cfg(test)]
#[path = "../../cma-api-tools/src/a2a/mod.rs"]
pub mod a2a;
#[cfg(not(test))]
pub use cma_api_rest::agent_page;
#[cfg(test)]
#[path = "../../cma-api-rest/src/agent_page.rs"]
pub mod agent_page;
#[cfg(not(test))]
pub use cma_api_conversation::agent_v2;
#[cfg(test)]
#[path = "../../cma-api-conversation/src/agent_v2/mod.rs"]
pub mod agent_v2;
#[cfg(test)]
#[path = "../../cma-api-conversation/src/decimal_cursor.rs"]
mod decimal_cursor;
#[cfg(test)]
#[path = "../../cma-api-conversation/src/replay_rules.rs"]
mod replay_rules;
#[cfg(not(test))]
pub use cma_api_conversation::agui;
#[cfg(test)]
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
#[cfg(test)]
#[path = "../../cma-api-rest/src/durable_recovery.rs"]
mod durable_recovery;
#[cfg(test)]
#[path = "../../cma-api-tools/src/request_rules.rs"]
mod request_rules;
#[cfg(not(test))]
pub use cma_api_tools::mcp;
#[cfg(test)]
#[path = "../../cma-api-tools/src/mcp/mod.rs"]
pub mod mcp;
#[cfg(test)]
mod mcp_deliverable_tests;
#[cfg(test)]
#[path = "../../cma-api-rest/src/model_budget_problem.rs"]
mod model_budget_problem;
#[cfg(test)]
#[path = "../../cma-api-rest/src/model_funding_problem.rs"]
mod model_funding_problem;
#[cfg(not(test))]
pub use cma_api_tools::pty;
#[cfg(test)]
#[path = "../../cma-api-tools/src/pty/mod.rs"]
pub mod pty;
#[cfg(test)]
mod pty_tests;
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
#[cfg(not(test))]
pub use cma_api_conversation::responses;
#[cfg(test)]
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

#[cfg(test)]
use cma_api_rest::{previous_conflict, request_preferences, tool_exit_codes, ResponseBinding};

#[cfg(test)]
use cma_api_rest::{
    creation_binding_valid, creation_key, desktop_origin_allowed, embed_identifier_valid,
    entry_cookie_attributes, entry_ids, entry_intent_fresh, guild_share_person_allowed,
    idempotency_header, issue_entry_intent, key_allowed, live_event_allowed, lower_hex_bytes,
    model_lineage, normalized_request_id, operator_key_valid, owner_session_authority, page_limit,
    profile_page_limit, profile_reader_allowed, profile_revision_visible, public_trigger_id,
    read_idempotent_body, request_activity_plan, require_idempotency_key, reservation,
    runtime_update, subject_header, ticket_payload, transcript_continuation, transfer_charge,
    verify_launch_subject, worker_digest_request, worker_lookup_answer, ExpectedSubjectError,
    OutcomeCodeEdit, RequestActivity, RequestActivityPlan, WorkerRequestError,
};

#[cfg(test)]
pub use cma_api_rest::{HttpProblem, IdempotencyProblem, REQUEST_ID_LENGTH};

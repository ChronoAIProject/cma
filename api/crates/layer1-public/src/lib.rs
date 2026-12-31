//! Public-boundary foundations retained while the resource APIs are rebuilt.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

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
pub mod mcp;
#[cfg(test)]
mod mcp_deliverable_tests;
#[cfg(test)]
#[path = "../../cma-api-rest/src/model_budget_problem.rs"]
mod model_budget_problem;
#[cfg(test)]
#[path = "../../cma-api-rest/src/model_funding_problem.rs"]
mod model_funding_problem;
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
#[cfg(not(test))]
pub use cma_api_conversation::responses;
#[cfg(test)]
#[path = "../../cma-api-conversation/src/responses/mod.rs"]
pub mod responses;
#[cfg(not(test))]
#[path = "rest_facade.rs"]
pub mod rest;
#[cfg(test)]
#[path = "../../cma-api-rest/src/rest/mod.rs"]
pub mod rest;
#[cfg(test)]
#[path = "rest_facade.rs"]
mod rest_composition;
#[cfg(test)]
#[path = "rest/native_tests/mod.rs"]
mod native_tests;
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

const TOOL_PROBLEMS: cma_api_tools::ProblemRenderer = cma_api_tools::ProblemRenderer {
    document: rest::problem_document,
    response: rest::problem_response,
};

#[cfg(test)]
#[path = "../../cma-api-rest/src/agent_admission_rules.rs"]
mod agent_admission_rules;

#[cfg(test)]
#[path = "../../cma-api-rest/src/idempotency_guard.rs"]
mod idempotency_guard;

#[cfg(test)]
use cma_api_rest::{
    admin_access_rules, admin_money_failure_rules, admin_permission_rules,
    agent_access_approval, agent_artifact_rules, agent_share_link_rules,
    attachment_upload_rules, audit_filter_rules, browser_diagnostics_rules, cached_document,
    deletion_rules, document_read_rules, export_package_rules, guild_permission_rules,
    http_observation_rules, identity_custody, image_manager_retirement_rules, money_rules,
    openapi_cache_rules, operator_rules, previous_conflict, refusal_rules, release_rules,
    request_preferences, revocation_read_rules, tool_exit_codes, trigger_button_rules,
    trigger_publish_rules, ResponseBinding,
};

#[cfg(test)]
use cma_api_rest::{
    agent_file_rules, agent_profile_rules, binding_route_rules, capacity_split, creation_key,
    desktop_header_allowed, embed_identifier_valid, entry_cookie_attributes, entry_cookie_value,
    entry_ids, entry_intent_fresh, entry_navigation, entry_origin, guild_subject_allowed,
    idempotency_header, issue_entry_intent, keep_path_item, key_allowed, launch_subject_problem,
    live_event_allowed, lower_hex_bytes, marketplace_profile_rules, model_lineage,
    normalized_request_id, operator_key_valid, owner_session_authority, page_limit,
    parse_entry_timestamp, profile_page_limit, profile_reader_allowed, public_trigger_id,
    publish_activity_fields, read_idempotent_body, redeem_taken_attachment_ticket,
    require_idempotency_key, reservation, revision_reader_allowed, runtime_update,
    sandbox_profile_rules, scrub_request_activity, selected_path, single_header, subject_header,
    ticket_remaining_live, transcript_continuation, transfer_charge, unpooled_reserve,
    verify_launch_subject, worker_answer, worker_digest_request, worker_refusal,
    ExpectedSubjectError, OutcomeCodeEdit, RequestActivity, RequestActivityPlan,
    TakenAttachmentTicket, WorkerAnswer,
};

#[cfg(test)]
use cma_api_rest::{
    account_read_evidence, account_read_matches, guild_management_allowed, management_audit,
    subscription_attribution, subscription_caller_plan, SubscriptionCallerPlan,
};

#[cfg(test)]
use cma_api_rest::answer_deliverable_rules;

#[cfg(test)]
use cma_api_rest::{native_endpoint_allowed, NativeEndpointFacts, NativeEndpointIp};

#[cfg(test)]
use cma_api_rest::{exact_prefer_field_matches, sandbox_usage_rules};

#[cfg(test)]
pub use cma_api_rest::{HttpProblem, IdempotencyProblem, REQUEST_ID_LENGTH};

#[cfg(test)]
use cma_api_rest::http_observation_rules::*;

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
#[cfg(not(test))]
pub use cma_api_rest::stream_telemetry;
#[cfg(test)]
use cma_api_rest::rest as subscription_sign_in;
#[cfg(test)]
use cma_api_rest::{
    cached_document, diagnostic_correlation, http_observation_method, retained_context_route,
    retired_image_edge_probe,
};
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
use cma_api_rest::{previous_conflict, request_preferences, tool_exit_codes, ResponseBinding};

#[cfg(test)]
use layer2_core::{
    operation::valid_idempotency_key, Authorization, Caller, CoreError, OperationClaim,
    PageRequest, StoreError, SubjectId, DEFAULT_PAGE_SIZE,
};

#[cfg(test)]
use cma_api_rest::{
    account_deletion_acknowledged, account_deletion_problem_metadata, capacity_split, creation_key,
    desktop_header_allowed, embed_identifier_valid, entry_cookie_attributes,
    entry_cookie_placement, entry_cookie_value, entry_ids, entry_navigation, entry_origin,
    first_named_entry_cookie, idempotency_header, issue_entry_intent, keep_path_item, key_allowed,
    launch_subject_problem, live_event_allowed, lower_hex_bytes, model_lineage,
    normalized_request_id, operator_key_valid, page_limit, plan_account_deletion,
    profile_page_limit, profile_reader_allowed, public_trigger_id, publish_activity_fields,
    read_idempotent_body, require_idempotency_key, reservation, resolve_verified_caller,
    revision_reader_allowed, runtime_update, scrub_request_activity, selected_path, single_header,
    redeem_taken_attachment_ticket, subject_header, ticket_remaining_live, transcript_continuation,
    transfer_charge, unpooled_reserve, TakenAttachmentTicket,
    verify_launch_subject, verify_resource_context, worker_answer, worker_digest_request,
    worker_refusal, AccountDeletionAdmissionError, AccountDeletionRefusal, ExpectedSubjectError,
    OutcomeCodeEdit, RequestActivity, RequestActivityPlan, WorkerAnswer,
};
#[cfg(test)]
use cma_api_rest::{
    activity_cursor_evidence, activity_cursor_position, activity_filter_query,
    native_endpoint_allowed, owner_redemption_allowed, plan_admin_admission_command,
    recovery_command_result, recovery_credential_allowed, recovery_request_allowed,
    retain_recovery_deadline, NativeEndpointFacts, NativeEndpointIp, ResourceCredentialClass,
};
#[cfg(test)]
use cma_api_rest::{
    recovery_problem_metadata, recovery_receipt_key, recovery_receipt_retry_at,
    recovery_unrecorded_commit, RecoveryReceiptPhase, RecoveryRefusal, RecoveryRequestIdentity,
    RecoveryUnrecordedCommit,
};

#[cfg(test)]
use cma_api_rest::{
    account_read_evidence, account_read_matches, guild_management_allowed, management_audit,
    subscription_attribution,
};

#[cfg(test)]
use cma_api_rest::{
    export_continuation, export_payload_fits, export_role, export_turn, ExportTurn,
};

#[cfg(test)]
pub use cma_api_rest::{HttpProblem, IdempotencyProblem, REQUEST_ID_LENGTH};

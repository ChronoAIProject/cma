//! Authentication adapters implement these CMA-owned provider routes.
use serde::Deserialize;
use serde_json::Value;
use utoipa::ToSchema;

mod to_cma_gateway;
pub use to_cma_gateway::AgentDelegationIdentityRequest;
pub use to_cma_gateway::AgentDelegationOperationRequest;

#[utoipa::path(post, path = "/api/v1/agent-delegations/identity", tag = "agent delegations",
    request_body = AgentDelegationIdentityRequest,
    responses((status = 200, body = Object, description = "Linked subject or CMA sign-in URL; no user credential is returned"), (status = 400), (status = 401), (status = 403), (status = 404), (status = 409), (status = 503)))]
#[allow(dead_code)]
pub(super) fn identity() {}

#[utoipa::path(post, path = "/api/v1/agent-delegations/operations", tag = "agent delegations",
    request_body = AgentDelegationOperationRequest,
    responses((status = 200, body = Object, description = "Operation result envelope {status,body}; accepted Responses calls return response_id and command_id"), (status = 400), (status = 401), (status = 403), (status = 404), (status = 409), (status = 503)))]
#[allow(dead_code)]
pub(super) fn operation() {}

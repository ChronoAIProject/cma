use super::*;
use crate::binding_route_rules::{
    binding_operation_header, binding_owner, binding_reset_mode, binding_reset_result,
    BindingOwner, BindingResetMode,
};
use axum::routing::post;
use layer2_core::{
    resource_access::ResourceOwner,
    sandbox::binding::{
        ConversationResetReceipt, ConversationResetRequest, ProfileTransferRequest,
    },
    AgentId, SubjectId,
};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetConversationRequest {
    pub expected_agent_id: String,
    pub owner: String,
    pub organization: bool,
    pub idempotency_binding_id: String,
    pub request_digest: String,
    /// Read the retained receipt without running reset admission. Absence returns 204.
    #[serde(default)]
    pub receipt_only: bool,
}
#[derive(Serialize, ToSchema)]
pub struct ConversationResetView {
    pub binding_id: String,
    pub generation: u64,
    pub conversation_id: String,
    pub incarnation: u64,
    pub previous_agent_id: String,
    pub previous_conversation_id: String,
    pub successor_agent_id: String,
    pub state: String,
}

pub fn binding_conversation_reset_router(service: Arc<BindingService>, enabled: bool) -> Router {
    Router::new()
        .route(
            "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/resets",
            post(reset),
        )
        .route(
            "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/profile-transfers",
            post(transfer),
        )
        .with_state(BindingRouteState {
            service,
            native_endpoint: None,
            native_advertisement_aliases: vec![],
            preparation_enabled: false,
            reset_enabled: enabled,
        })
        .layer(axum::middleware::from_fn(no_store))
}

#[utoipa::path(post, operation_id = "reset_binding_conversation",
    path = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/resets",
    tag = "provider bindings", params(("binding_id" = String, Path), ("conversation_id" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = ResetConversationRequest,
    responses((status = 200, body = ConversationResetView), (status = 204, description = "No retained receipt for a receipt-only request"), (status = 400), (status = 401), (status = 403), (status = 404), (status = 409), (status = 503)))]
// formal: core — Preserve exact key admission, owner identity and receipt-only dispatch. | binding_route_rules::binding_reset_mode
async fn reset(
    State(state): State<BindingRouteState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((binding_id, conversation_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Result<Json<ResetConversationRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(e) => return super::super::BodyProblem::from(e).into_response(),
    };
    let key = match operation_header(&headers) {
        Ok(key) => key,
        Err(value) => return error(value),
    };
    let owner = resource_owner(body.organization, body.owner);
    let request = ConversationResetRequest {
        binding_id,
        conversation_id,
        expected_agent_id: AgentId(body.expected_agent_id),
        owner,
        manager: caller.subject.clone(),
        operation_id: key.into(),
        request_digest: body.request_digest,
        idempotency_binding_id: body.idempotency_binding_id,
    };
    let result = match binding_reset_mode(body.receipt_only) {
        BindingResetMode::Receipt => {
            state
                .service
                .conversation_reset_receipt(&caller, request)
                .await
        }
        BindingResetMode::Reset => state
            .service
            .reset_conversation(&caller, request, state.reset_enabled)
            .await
            .map(Some),
    };
    match binding_reset_result(result) {
        Ok((status, Some(receipt))) => (
            StatusCode::from_u16(status).expect("checked reset status"),
            Json(ConversationResetView::from(receipt)),
        )
            .into_response(),
        Ok((status, None)) => StatusCode::from_u16(status)
            .expect("checked reset status")
            .into_response(),
        Err(e) => error(e),
    }
}

// formal: core — Return only the single observed operation key, preserving the legacy text fallback. | binding_route_rules::binding_operation_header
fn operation_header(headers: &HeaderMap) -> Result<&str, BindingError> {
    binding_operation_header(
        headers.get_all("idempotency-key").iter().count(),
        headers
            .get("idempotency-key")
            .and_then(|header| header.to_str().ok()),
    )
    .map_err(|()| BindingError::InvalidRequest("one Idempotency-Key is required".into()))
}

// formal: core — Preserve the exact selected Person or Organization owner. | binding_route_rules::binding_owner
fn resource_owner(organization: bool, value: String) -> ResourceOwner {
    match binding_owner(organization, SubjectId::new(value)) {
        BindingOwner::Organization(subject) => ResourceOwner::Organization { subject },
        BindingOwner::Person(subject) => ResourceOwner::Person { subject },
    }
}

impl From<ConversationResetReceipt> for ConversationResetView {
    fn from(receipt: ConversationResetReceipt) -> Self {
        Self {
            binding_id: receipt.request.binding_id,
            generation: receipt.previous.generation,
            conversation_id: receipt.request.conversation_id,
            incarnation: receipt.head.incarnation,
            previous_agent_id: receipt.previous.agent_id.to_string(),
            previous_conversation_id: receipt.previous.conversation_id,
            successor_agent_id: receipt.head.successor.agent_id.to_string(),
            state: "reserved".into(),
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransferConversationRequest {
    pub destination_binding_id: String,
    pub expected_agent_id: String,
    pub expected_generation: u64,
    pub expected_destination_generation: u64,
    pub expected_incarnation: u64,
    pub owner: String,
    pub organization: bool,
    pub request_digest: String,
}

#[derive(Serialize, ToSchema)]
pub struct ProfileTransferView {
    pub source_binding_id: String,
    pub source_generation: u64,
    pub source_incarnation: u64,
    pub source_agent_id: String,
    pub source_conversation_id: String,
    pub conversation_id: String,
    pub destination_binding_id: String,
    pub destination_generation: u64,
    pub destination_agent_id: String,
    pub destination_worktree_id: String,
    pub state: String,
}

#[utoipa::path(post, operation_id = "transfer_binding_profile_conversation",
    path = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/profile-transfers",
    tag = "provider bindings", params(("binding_id" = String, Path), ("conversation_id" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = TransferConversationRequest,
    responses((status = 200, body = ProfileTransferView), (status = 400), (status = 401), (status = 403), (status = 404), (status = 409), (status = 503)))]
// formal: core — Preserve one exact operation key and actual owner before applying the transfer. | binding_route_rules::binding_operation_header
async fn transfer(
    State(state): State<BindingRouteState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((binding_id, conversation_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Result<Json<TransferConversationRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(e) => return super::super::BodyProblem::from(e).into_response(),
    };
    let key = match operation_header(&headers) {
        Ok(key) => key,
        Err(value) => return error(value),
    };
    let owner = resource_owner(body.organization, body.owner);
    let request = ProfileTransferRequest {
        source_binding_id: binding_id,
        destination_binding_id: body.destination_binding_id,
        conversation_id,
        expected_agent_id: AgentId(body.expected_agent_id),
        expected_generation: body.expected_generation,
        expected_destination_generation: body.expected_destination_generation,
        expected_incarnation: body.expected_incarnation,
        owner,
        manager: caller.subject.clone(),
        operation_id: key.into(),
        request_digest: body.request_digest,
    };
    let observed = state
        .service
        .transfer_profile_conversation(&caller, request, state.reset_enabled)
        .await;
    match binding_result(observed, StatusCode::OK.as_u16()) {
        Ok((status, receipt)) => (
            StatusCode::from_u16(status).expect("checked transfer status"),
            Json(ProfileTransferView {
                source_binding_id: receipt.request.source_binding_id,
                source_generation: receipt.request.expected_generation,
                source_incarnation: receipt.request.expected_incarnation,
                source_agent_id: receipt.request.expected_agent_id.to_string(),
                source_conversation_id: receipt.source_conversation_id,
                conversation_id: receipt.request.conversation_id,
                destination_binding_id: receipt.request.destination_binding_id,
                destination_generation: receipt.destination_generation,
                destination_agent_id: receipt.destination_agent_id.to_string(),
                destination_worktree_id: receipt.destination_worktree_id.to_string(),
                state: "reserved".into(),
            }),
        )
            .into_response(),
        Err(e) => error(e),
    }
}
#[derive(utoipa::OpenApi)]
#[openapi(
    paths(reset, transfer),
    components(schemas(
        ResetConversationRequest,
        ConversationResetView,
        TransferConversationRequest,
        ProfileTransferView
    ))
)]
struct ResetApiDoc;
pub(crate) fn document() -> utoipa::openapi::OpenApi {
    <ResetApiDoc as utoipa::OpenApi>::openapi()
}

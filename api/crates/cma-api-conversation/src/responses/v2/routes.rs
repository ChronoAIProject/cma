use super::{
    error,
    read_cycle::{read_category, ObservationFailures},
    ResponsesV2State,
};
use crate::replay_rules::{
    minimal_receipt, submission_alias, submission_body, submission_failure, submission_key,
    submission_path, submission_revision, BindingSource, MinimalReceiptFailure, SubmissionFailure,
    SubmissionPath, SubmissionProblem, SubmissionRefusal,
};
use crate::AuthenticatedResourceCaller;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::agent_io::{CommandAdmissionError, CommandLedgerError, CommandSubmissionSource},
    AgentId,
};
use serde_json::Value;
use std::collections::BTreeMap;
type Auth = Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>;
pub(super) type Opening =
    Option<axum::Extension<layer2_core::account_deletion::OpeningAccountStanding>>;

#[path = "routes_authority.rs"]
mod authority;
use authority::{authorize, ReadPolicy};

#[path = "routes_output.rs"]
pub(super) mod output;
#[path = "routes_retained_output.rs"]
pub(super) mod retained_output;

#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub(super) struct CreateV2ResponseRequest {
    conversation: Option<Value>,
    input: Value,
    stream: bool,
    model: Option<String>,
    metadata: Option<BTreeMap<String, String>>,
    event_context: Option<super::event_context::EventContext>,
    /// Admit only while this terminal Turn is still the latest, with no intervening input.
    #[schema(minimum = 1, maximum = 9223372036854775807_u64)]
    after_turn_sequence: Option<u64>,
    answer_context: Option<crate::conversation::AnswerContextRequest>,
    task_acceptance: Option<crate::rest::task_acceptance_shapes::TaskAcceptanceRequestView>,
    /// Exact provider binding generation; valid only with a binding credential.
    #[schema(minimum = 1)]
    binding_generation: Option<u64>,
    store: Option<bool>,
}
#[utoipa::path(
    post, path = "/api/v2/responses", tag = "responses v2",
    request_body = CreateV2ResponseRequest,
    params(("Idempotency-Key" = Option<String>, Header)),
    responses(
        (status = 200, body = String, content_type = "text/event-stream"),
        (status = 400, description = "Malformed or missing JSON (invalid_json)", body = error::ResponsesV2ErrorEnvelope),
        (status = 409, description = "Command admission conflict", body = error::ResponsesV2ErrorEnvelope),
        (status = 422, description = "Invalid request fields or reuse of a message key with different input (agent_command_key_conflict)", body = error::ResponsesV2ErrorEnvelope)
    )
)]
// formal: no decision — Forward the original request without a URL Agent.
pub(super) async fn create(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    submit(state, auth, headers, body, None).await
}
#[utoipa::path(
    post, path = "/api/v2/agents/{agent_id}/responses", tag = "responses v2",
    request_body = CreateV2ResponseRequest,
    params(("agent_id" = String, Path), ("Idempotency-Key" = Option<String>, Header),
        ("Prefer" = Option<String>, Header, description = "For keyed Agent input, return=minimal requests only the authorized receipt IDs.")),
    responses(
        (status = 200, body = String, content_type = "text/event-stream"),
        (status = 204, description = "Durable input receipt. Observe the Agent or response independently.", headers(
            ("x-cma-command-id" = String), ("x-cma-response-id" = String), ("Preference-Applied" = String))),
        (status = 400, description = "Malformed or missing JSON (invalid_json)", body = error::ResponsesV2ErrorEnvelope),
        (status = 409, description = "Command admission conflict", body = error::ResponsesV2ErrorEnvelope),
        (status = 422, description = "Invalid request fields or reuse of a message key with different input (agent_command_key_conflict)", body = error::ResponsesV2ErrorEnvelope)
    )
)]
// formal: no decision — Forward the original request with the URL Agent.
pub(super) async fn create_alias(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    Path(agent_id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    submit(state, auth, headers, body, Some(AgentId(agent_id))).await
}
// formal: no decision — Render the matching public error for the selected request refusal.
fn submission_problem(problem: SubmissionProblem) -> Response {
    match problem {
        SubmissionProblem::Credential => error::unauthenticated(),
        SubmissionProblem::Json => error::error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "A JSON response request is required.",
            Some("body"),
        ),
        SubmissionProblem::DuplicateKey => error::field(
            "Idempotency-Key",
            "invalid_idempotency_key",
            "Supply one idempotency key.",
        ),
        SubmissionProblem::Key => error::field(
            "Idempotency-Key",
            "invalid_idempotency_key",
            "The idempotency key is invalid.",
        ),
        SubmissionProblem::Event => error::error(
            StatusCode::FORBIDDEN,
            "binding_key_required",
            "Event context requires a current binding key.",
            Some("event_context"),
        ),
        SubmissionProblem::Generation => error::field(
            "binding_generation",
            "invalid_binding_generation",
            "Supply a positive generation only with a binding key.",
        ),
    }
}

// formal: core — Apply the selected credential, binding and receipt path before admitting the command. | replay_rules::submission_path
async fn submit(
    state: ResponsesV2State,
    auth: Auth,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
    alias: Option<AgentId>,
) -> Response {
    let caller = auth.as_ref().ok().and_then(|auth| {
        auth.credential
            .as_ref()
            .map(|credential| (auth, credential))
    });
    let ((auth, credential), Json(mut body)) = match submission_body(caller, body.map_err(|_| ())) {
        Ok(ready) => ready,
        Err(problem) => return submission_problem(problem),
    };
    let mut keys = headers.get_all("idempotency-key").iter();
    let supplied_key = match submission_key(
        keys.next().map(|value| value.to_str().map_err(|_| ())),
        keys.next().map(|value| value.as_bytes()),
    ) {
        Ok(value) => value,
        Err(problem) => return submission_problem(problem),
    };
    let key = supplied_key
        .map(str::to_owned)
        .unwrap_or_else(|| AgentCommandId::generate().to_string());
    let source = BindingSource::from(auth.context.credential_source);
    let credential_deadline = auth.context.credential_deadline();
    let generation = body
        .as_object_mut()
        .and_then(|body| body.remove("binding_generation"))
        .map(|value| value.as_u64());
    let path = match submission_path(
        source,
        body.get("event_context"),
        generation,
        alias.as_ref(),
        body.get("conversation"),
        supplied_key,
        crate::agent_v2::preference(&headers, "return=minimal"),
    ) {
        Ok(value) => value,
        Err(problem) => return submission_problem(problem),
    };
    let (binding, expected_generation, parse_alias, receipt_only) = match path {
        SubmissionPath::Binding {
            generation,
            parse_alias,
        } => (true, generation, parse_alias.cloned(), false),
        SubmissionPath::Minimal => (false, None, alias.clone(), true),
        SubmissionPath::Stream => (false, None, alias.clone(), false),
    };
    let binding_policy = if binding {
        match state.submission_policy(auth, expected_generation).await {
            Ok(policy) => Some(policy),
            Err(error) => return *error,
        }
    } else {
        None
    };
    let binding_generation = binding_policy.as_ref().map(|policy| policy.generation);
    let mut submission = match super::parse::parse(body, parse_alias, key) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let routed = if binding {
        if let (Some(router), Some(event)) =
            (&state.event_router, submission.command.external_event_mut())
        {
            match router
                .route_at_generation(
                    auth,
                    event,
                    binding_generation.expect("binding generation pinned"),
                )
                .await
            {
                Ok(value) => value,
                Err(error) => return super::routing::error(error),
            }
        } else {
            None
        }
    } else {
        None
    };
    submission.agent_id = if let Some(agent) = routed {
        agent
    } else {
        match state
            .resolve_conversation(
                auth,
                &submission.agent_id,
                binding_generation,
                submission.command.external_event_mut(),
            )
            .await
        {
            Ok(id) => id,
            Err(error) => return *error,
        }
    };
    if binding {
        if let Some(alias) = alias {
            let alias = match state
                .resolve_conversation(auth, &alias, binding_generation, None)
                .await
            {
                Ok(id) => id,
                Err(error) => return *error,
            };
            if !submission_alias(alias.as_str(), submission.agent_id.as_str()) {
                return error::field(
                    "conversation",
                    "conversation_alias_mismatch",
                    "conversation must match the Agent selected by the URL.",
                );
            }
        }
    }
    let policy_revision = submission_revision(
        submission.command.external_event(),
        binding_policy
            .as_ref()
            .and_then(|policy| policy.sender_context_revision),
    );
    if policy_revision.is_some() {
        match tokio::time::timeout(
            std::time::Duration::from_secs(5),
            state.apply_sender_context(
                auth,
                &mut submission,
                binding_generation.expect("binding policy"),
            ),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return *error,
            Err(_) => return super::routing::error(super::BindingRouteError::SenderUnavailable),
        }
    }
    let admission = if binding {
        state
            .commands
            .admit_at_binding_revision(
                &auth.context,
                credential.value(),
                CommandSubmissionSource::Api,
                submission.clone(),
                policy_revision,
            )
            .await
    } else {
        state
            .commands
            .admit_at_sandbox_fence(
                &auth.context,
                credential.value(),
                CommandSubmissionSource::Api,
                submission.clone(),
                None,
            )
            .await
    };
    let retained_message = || {
        state.commands.retained_binding_message(
            &auth.context,
            credential.value(),
            &submission.agent_id,
            &submission.idempotency_key,
        )
    };
    let admitted = match admission {
        Ok(value) => value,
        Err(value) => {
            let failure = match &value {
                CommandAdmissionError::Ledger(CommandLedgerError::IdempotencyConflict) => {
                    SubmissionFailure::KeyConflict
                }
                CommandAdmissionError::Ledger(CommandLedgerError::KnownAborted) => {
                    SubmissionFailure::RolledBack
                }
                _ => SubmissionFailure::Other,
            };
            match submission_failure(
                source,
                failure,
                submission.command.external_event(),
                policy_revision,
                supplied_key,
            ) {
                SubmissionRefusal::ReplaySender => {
                    match state.replay_sender_context(auth, &submission).await {
                        Ok(Some(replay)) => match state
                            .commands
                            .admit_at_binding_revision(
                                &auth.context,
                                credential.value(),
                                CommandSubmissionSource::Api,
                                replay,
                                None,
                            )
                            .await
                        {
                            Ok(value) => value,
                            Err(CommandAdmissionError::Ledger(
                                CommandLedgerError::IdempotencyConflict,
                            )) => {
                                return error::retained_message_conflict(retained_message().await);
                            }
                            Err(value) => return error::binding_admission(value),
                        },
                        Ok(None) => {
                            return error::retained_message_conflict(retained_message().await)
                        }
                        Err(response) => return *response,
                    }
                }
                SubmissionRefusal::RetainedConflict => {
                    return error::retained_message_conflict(retained_message().await)
                }
                SubmissionRefusal::KeyConflict => return error::message_key_reused(),
                SubmissionRefusal::Binding => return error::binding_admission(value),
                SubmissionRefusal::Aborted => return error::admission_aborted(),
                SubmissionRefusal::Personal => return error::admission(value),
            }
        }
    };
    if receipt_only {
        let id = match minimal_receipt(
            credential_deadline.map(|deadline| tokio::time::Instant::now().cmp(&deadline)),
            admitted
                .receipt
                .response_id
                .as_ref()
                .map(AgentResponseId::as_str),
        ) {
            Ok(id) => id,
            Err(MinimalReceiptFailure::Expired) => return error::unauthenticated(),
            Err(MinimalReceiptFailure::MissingResponse) => {
                return error::admission(CommandLedgerError::Corrupt.into())
            }
        };
        return (
            StatusCode::NO_CONTENT,
            [
                ("preference-applied", "return=minimal"),
                ("cache-control", "private, no-store"),
                ("x-cma-command-id", admitted.receipt.command_id.as_str()),
                ("x-cma-response-id", id),
            ],
        )
            .into_response();
    }
    let mut failures =
        ObservationFailures::new(crate::rest::request_id_from_headers(&headers), true, None);
    failures.bind(&admitted.receipt);
    let authorization = match state
        .reads
        .authorize_event_stream(
            &auth.context,
            Some(credential.value()),
            &admitted.receipt.agent_id,
        )
        .await
    {
        Ok(value) => value,
        Err(value) => {
            failures.record_open(("authorization_open", read_category(&value)));
            return error::read(value);
        }
    };
    super::stream::open(
        state,
        authorization,
        admitted.receipt,
        None,
        Some(admitted.turn_sequence.is_some()),
        failures,
    )
    .await
}

#[utoipa::path(
    get, path = "/api/v2/responses/{response_id}", tag = "responses v2",
    params(("response_id" = String, Path)),
    responses(
        (status = 200, body = super::V2ResponseObject),
        (status = 404, description = "Response is missing or current access cannot be established (response_not_found)", body = error::ResponsesV2ErrorEnvelope),
        (status = 503, description = "Caller-wide access checks or an authorized read are temporarily unavailable (response_unavailable)", body = error::ResponsesV2ErrorEnvelope,
            headers(("Retry-After" = u64, description = "Seconds to wait before retrying")))
    )
)]
// formal: core — Require the authorized read and enforce its response size bound. | replay_rules::stream_payload_fits
pub(super) async fn retrieve(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    opening: Opening,
    Path(id): Path<String>,
    query: Result<Query<BTreeMap<String, String>>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(auth) = auth else {
        return error::unauthenticated();
    };
    if let Err(error) = super::read_query::retrieve(query) {
        return *error;
    }
    let (authorization, status) = match authorize(
        &state,
        &auth,
        &AgentResponseId(id),
        opening.as_deref(),
        None,
        ReadPolicy::Concealed,
    )
    .await
    {
        Ok(value) => value,
        Err(value) => return *value,
    };
    match super::stream::snapshot(&state, &authorization, &status.receipt).await {
        Ok((response, _)) => {
            if state.reads.shared_observation_enabled()
                && serde_json::to_vec(&response).map_or(true, |bytes| {
                    !crate::replay_rules::stream_payload_fits(
                        bytes.len(),
                        layer2_core::sandbox::store::indexed::OUTPUT_PAGE_BYTES,
                    )
                })
            {
                return super::stream::pagination_required();
            }
            Json(response).into_response()
        }
        Err(value) => value,
    }
}
#[utoipa::path(
    get, path = "/api/v2/responses/{response_id}/events", tag = "responses v2",
    params(("response_id" = String, Path), ("starting_after" = Option<u64>, Query), ("Last-Event-ID" = Option<String>, Header)),
    responses(
        (status = 200, description = "Response event stream. If starting_after or Last-Event-ID is ahead of durable events and the cursor is checked after headers, the stream sends one event: error frame with JSON data carrying code invalid_replay_cursor and no SSE id, then closes.", body = String, content_type = "text/event-stream"),
        (status = 404, description = "Response is missing or current access cannot be established (response_not_found)", body = error::ResponsesV2ErrorEnvelope),
        (status = 422, description = "Invalid replay cursor before the stream opens (invalid_replay_cursor). Includes malformed, conflicting, and overflowing cursors, or a future cursor detected before headers.", body = error::ResponsesV2ErrorEnvelope),
        (status = 429, description = "Replay admission capacity exhausted", body = crate::rest::ProblemDocument,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "Seconds to wait before retrying replay"))),
        (status = 503, description = "Caller-wide access checks or an authorized read are temporarily unavailable before the stream opens (response_unavailable)", body = error::ResponsesV2ErrorEnvelope,
            headers(("Retry-After" = u64, description = "Seconds to wait before retrying")))
    )
)]
// formal: core — Validate the authorized response cursor before opening replay. | replay_rules::initial_paged_replay
pub(super) async fn replay(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    opening: Opening,
    Path(id): Path<String>,
    headers: HeaderMap,
    query: Result<Query<super::read_query::ReplayQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(auth) = auth else {
        return error::unauthenticated();
    };
    let after = match super::read_query::replay_cursor(query, &headers) {
        Ok(after) => after,
        Err(error) => return *error,
    };
    let mut failures =
        ObservationFailures::new(crate::rest::request_id_from_headers(&headers), false, after);
    let (authorization, status) = match authorize(
        &state,
        &auth,
        &AgentResponseId(id),
        opening.as_deref(),
        Some(&mut failures),
        ReadPolicy::Concealed,
    )
    .await
    {
        Ok(value) => value,
        Err(value) => return *value,
    };
    if crate::replay_rules::initial_paged_replay(after).is_none() {
        return error::field(
            "starting_after",
            "invalid_replay_cursor",
            "The replay cursor is out of range.",
        );
    }
    super::stream::open(
        state,
        authorization,
        status.receipt,
        after,
        status.turn_sequence.map(|_| true),
        failures,
    )
    .await
}

#[utoipa::path(get, path = "/api/v2", tag = "responses v2", responses((status = 200, body = Value)))]
// formal: core — Advertise the control surface only to an authenticated caller. | replay_rules::capabilities_access
pub(super) async fn capabilities(auth: Auth) -> Response {
    if !crate::replay_rules::capabilities_access(auth.as_ref().ok()) {
        return error::unauthenticated();
    }
    Json(serde_json::json!({
        "object":"cma.responses.capabilities", "version":2,
        "create":"/api/v2/responses", "agent_alias":"/api/v2/agents/{agent_id}/responses",
        "retrieve":"/api/v2/responses/{response_id}", "conversation":"/api/v2/conversations/{conversation_id}",
        "items":"/api/v2/conversations/{conversation_id}/items",
        "controls":{"path":"/api/v2/agents/{agent_id}/responses/{response_id}/controls",
            "observe":"GET","submit":"POST","commands":["cancel","steer","resolve_approval"],
            "idempotency_header":"Idempotency-Key","idempotency_required":true,
            "target":"bound_response_turn","completion":"command_delivery"},
        "retained_output":"/api/v2/responses/{response_id}/retained-output",
        "command_status":"/api/v2/commands/{command_id}",
        "queued_cancellation":{"path":"/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation",
            "observe":"GET","submit":"POST","idempotency_header":"Idempotency-Key","idempotency_required":true,
            "target":"unbound_response_command","completion":"source_cancelled"},
        "replay":{"path":"/api/v2/responses/{response_id}/events","cursor":"starting_after","header":"Last-Event-ID","durable":true},
        "creation":{"stream":true,"conversation":"existing_agent","previous_response_id":false,"store":true,"input":"user_text","model":"current_agent_settings","idempotency_header":"Idempotency-Key"},
        "output":{"standard_items":["message","mcp_call"],"text_deltas":"durable_message_commits","tools":"activity_only"},
        "companion":"/api/v1/agui/events?thread_id={agent_id}",
        "documentation":"https://github.com/ChronoAIProject/cma#public-interfaces"
    })).into_response()
}

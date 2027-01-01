use super::{error, ResponsesV2State};
use crate::replay_rules::{
    event_context_versions_match, require_event_context_key, EventContextCaller,
    EventContextKeyRefusal,
};
use crate::AuthenticatedResourceCaller;
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use cma_conversation_service::agent_command_service::CommandAdmissionError;
use layer2_core::{
    resource_access::CredentialSource,
    sandbox::agent_io::{CommandLedgerError, ExternalEventContext},
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::{Arc, OnceLock};
use tokio::time::Instant;

#[path = "event_context_diagnostics.rs"]
pub(super) mod diagnostics;

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct EventContext {
    schema_version: u16,
    channel_id: String,
    conversation_id: String,
    activity: Value,
    event_ref: String,
}

pub(super) fn parse(payload: Value) -> Result<ExternalEventContext, Box<Response>> {
    let invalid = || {
        Box::new(error::field(
            "event_context",
            "invalid_event_context",
            "Supply one complete schema-version-1 event context of at most 1 MiB.",
        ))
    };
    let wire: EventContext = serde_json::from_value(payload.clone()).map_err(|_| invalid())?;
    if !event_context_versions_match(
        wire.schema_version,
        wire.activity.get("schema_version").and_then(Value::as_u64),
    ) {
        return Err(invalid());
    }
    let event_id = wire
        .activity
        .get("event_id")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?
        .to_owned();
    let context = ExternalEventContext {
        provider_conversation_id: None,
        source_id: wire.channel_id,
        conversation_id: wire.conversation_id,
        event_id,
        reference: wire.event_ref,
        payload,
    };
    context.validate().map_err(|_| invalid())?;
    Ok(context)
}

#[utoipa::path(get, path = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}", tag = "provider bindings",
    params(("binding_id" = String, Path), ("conversation_id" = String, Path), ("event_id" = String, Path)),
    responses((status = 200, body = EventContext), (status = 401), (status = 403), (status = 404), (status = 503)))]
pub(super) async fn retrieve(
    State(state): State<ResponsesV2State>,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    Path((binding, conversation, event)): Path<(String, String, String)>,
    setups: Option<Extension<std::sync::Arc<layer2_core::bot_setups::BotSetupService>>>,
    entered: Option<Extension<Arc<OnceLock<Instant>>>>,
) -> Response {
    // The outer HTTP observer owns the pre-handler clock. This marker records
    // entry even when the handler future is subsequently cancelled.
    if let Some(Extension(entered)) = entered {
        entered.get_or_init(Instant::now);
    }
    let mut timing = diagnostics::Phase::new("handler");
    let response = retrieve_inner(state, auth, binding, conversation, event, setups).await;
    timing.response(response.status());
    response
}

async fn retrieve_inner(
    state: ResponsesV2State,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    binding: String,
    conversation: String,
    event: String,
    setups: Option<Extension<Arc<layer2_core::bot_setups::BotSetupService>>>,
) -> Response {
    let caller = match auth {
        Ok(auth) => EventContextCaller::Authenticated {
            binding_credential: auth.context.credential_source == CredentialSource::Binding,
            caller: auth,
        },
        Err(_) => EventContextCaller::Missing,
    };
    let auth = match require_event_context_key(caller) {
        Ok(auth) => auth,
        Err(EventContextKeyRefusal::Unauthenticated) => return error::unauthenticated(),
        Err(EventContextKeyRefusal::BindingRequired) => {
            return error::error(
                StatusCode::FORBIDDEN,
                "binding_key_required",
                "Event context requires a current binding key.",
                None,
            );
        }
    };
    if let (Some(Extension(setups)), Some(credential)) = (setups, auth.credential.as_ref()) {
        let result =
            diagnostics::setup(setups.context(&binding, credential.value(), &conversation, &event))
                .await;
        match result {
            Ok(Some(context)) => {
                return ([(header::CACHE_CONTROL, "no-store")], Json(context)).into_response()
            }
            Ok(None) => {}
            Err(layer2_core::bots::BotError::AccountDeletionInProgress) => {
                return crate::rest::account_deletion_problem(
                    layer2_core::account_deletion::AccountDeletionError::InProgress,
                )
            }
            Err(layer2_core::bots::BotError::Forbidden) => {
                return error::error(
                    StatusCode::FORBIDDEN,
                    "binding_key_required",
                    "Event context requires a current binding key.",
                    None,
                )
            }
            Err(_) => {
                return error::error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "event_context_unavailable",
                    "Event context is temporarily unavailable.",
                    None,
                )
            }
        }
    }
    let credential = auth.credential.as_ref().map(|value| value.value());
    let result = if state.retained_context_lookup {
        state
            .commands
            .external_event_context_for_source_buffered(
                &auth.context,
                credential,
                &binding,
                &conversation,
                &event,
            )
            .await
    } else {
        state
            .commands
            .external_event_context_for_source(
                &auth.context,
                credential,
                &binding,
                &conversation,
                &event,
            )
            .await
    };
    let response = match result {
        Ok(context) => Json(context.payload).into_response(),
        Err(CommandAdmissionError::Ledger(CommandLedgerError::NotFound)) => error::error(
            StatusCode::NOT_FOUND,
            "event_context_not_found",
            "This event context is unavailable to the binding.",
            None,
        ),
        Err(error) => super::error::admission(error),
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

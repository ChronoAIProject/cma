//! Public Agent name and system-instruction preferences.

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    sandbox::{Agent, AgentPreferencesUpdate},
    AgentId,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{
    agents::{execute_command, AgentRoutesState},
    idempotency::{IdempotencyKey, RequestBody},
    instance_problem::{
        configuration_write::{
            authorize_receipt, operation_problem, private_response, wants_reasons,
        },
        InstanceProblem,
    },
    BodyProblem,
};
use crate::{AuthenticatedCaller, AuthenticatedResourceCaller, DelegatedCredential};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateAgentPreferencesRequest {
    pub expected_revision: u64,
    /// Spaces around the name are removed. The result must contain 1 to 64 Unicode
    /// characters and no control characters.
    #[schema(min_length = 1)]
    pub title: Option<String>,
    pub system_prompt: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct AgentPreferencesView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub system_prompt: String,
    pub prompt_pending: bool,
    pub prompt_supported: bool,
    pub revision: u64,
}

impl TryFrom<UpdateAgentPreferencesRequest> for AgentPreferencesUpdate {
    type Error = InstanceProblem;
    fn try_from(value: UpdateAgentPreferencesRequest) -> Result<Self, Self::Error> {
        let update = match (value.title, value.system_prompt) {
            (Some(title), None) => Self::Title {
                expected_revision: value.expected_revision,
                title: title.trim().to_owned(),
            },
            (None, Some(system_prompt)) => Self::SystemPrompt {
                expected_revision: value.expected_revision,
                system_prompt,
            },
            _ => return Err(InstanceProblem::InvalidRequest),
        };
        update.validate().map_err(|_| match &update {
            Self::Title { .. } => InstanceProblem::InvalidAgentName,
            Self::SystemPrompt { .. } => InstanceProblem::InvalidRequest,
        })?;
        Ok(update)
    }
}
impl AgentPreferencesView {
    async fn from_agent(
        agent: &Agent,
        service: &cma_conversation_service::AgentOperationService,
    ) -> Self {
        Self {
            title: agent
                .conversation
                .preferences
                .title
                .clone()
                .or_else(|| agent.title.clone()),
            system_prompt: service.owner_system_prompt(agent),
            prompt_pending: agent.settings_pending(),
            prompt_supported: service.system_prompt_supported(agent).await,
            revision: agent.conversation.preferences.revision,
        }
    }
}

#[utoipa::path(get, operation_id = "read_agent_preferences", path = "/api/v1/agents/{id}/preferences", tag = "agents",
    params(("id" = String, Path)), responses((status = 200, body = AgentPreferencesView),
    (status = 404, body = crate::rest::ProblemDocument)))]
pub(crate) async fn read(
    State(state): State<AgentRoutesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
) -> Result<
    (
        [(header::HeaderName, &'static str); 1],
        Json<AgentPreferencesView>,
    ),
    InstanceProblem,
> {
    let id = AgentId(id);
    let (agent, authority) = if let Some(resource) = &resource {
        let read = state
            .reads
            .configuration_authorized(
                &resource.context,
                resource.credential.as_ref().map(DelegatedCredential::value),
                &id,
            )
            .await?;
        (read.lineage.agent.clone(), Some(read))
    } else {
        (state.reads.lineage(&caller, &id).await?.agent, None)
    };
    let view = AgentPreferencesView::from_agent(&agent, &state.agent_operations).await;
    if let Some(authority) = &authority {
        state.reads.validate_configuration_read(authority).await?;
    }
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(view)))
}

#[utoipa::path(patch, operation_id = "update_agent_preferences", path = "/api/v1/agents/{id}/preferences", tag = "agents",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header),
        ("Prefer" = Option<String>, Header, description = "Use cma-settings-reasons for the original write reason")),
    request_body = UpdateAgentPreferencesRequest,
    responses((status = 200, body = AgentPreferencesView),
    (status = 409, body = crate::rest::ProblemDocument),
    (status = 422, description = "invalid_agent_request for an invalid Agent name", body = crate::rest::ProblemDocument)))]
pub(crate) async fn update(
    State(state): State<AgentRoutesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    key: IdempotencyKey,
    body: Result<RequestBody<UpdateAgentPreferencesRequest>, BodyProblem>,
) -> Response {
    let service = state.agent_operations.clone();
    let operation_caller = caller.clone();
    let reason_requested = wants_reasons(&headers);
    // Every request, including cached success replay, needs current permission.
    let read = match authorize_receipt(
        &state.reads,
        &caller,
        resource.as_ref(),
        &AgentId(id.clone()),
    )
    .await
    {
        Ok(read) => read,
        Err(problem) => return private_response(problem.into_response()),
    };
    let reads = state.reads.clone();
    let response = execute_command(
        &state,
        &caller,
        key,
        format!("agent:preferences:{id}"),
        body,
        move |body| async move {
            let preferences = body.try_into()?;
            let agent = if let Some(resource) = resource {
                let authority = reads
                    .authorize_preferences_update(
                        &resource.context,
                        resource.credential.as_ref().map(DelegatedCredential::value),
                        &AgentId(id),
                        &preferences,
                    )
                    .await?;
                service
                    .update_preferences_authorized(&authority)
                    .await
                    .map_err(|error| operation_problem(error, reason_requested))?
            } else {
                service
                    .update_preferences(&operation_caller, &AgentId(id), preferences)
                    .await
                    .map_err(|error| operation_problem(error, reason_requested))?
            };
            Ok(Json(AgentPreferencesView::from_agent(&agent, &service).await).into_response())
        },
    )
    .await;
    if let Some(read) = &read {
        if let Err(error) = state.reads.validate_configuration_read(read).await {
            return private_response(InstanceProblem::from(error).into_response());
        }
    }
    private_response(response)
}

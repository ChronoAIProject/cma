//! Per-Agent live settings and durable replay.

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    profiles::{PermissionLevel, ThinkingEffort},
    sandbox::{Agent, AgentSettings, RetainedChoiceWarning},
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
pub(crate) struct UpdateAgentSettingsRequest {
    pub model: String,
    #[schema(example = "high")]
    pub reasoning_effort: String,
    #[schema(example = "autonomous")]
    pub permission_mode: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct AgentSettingsView {
    pub model: String,
    pub reasoning_effort: String,
    pub permission_mode: String,
    /// A previous update is awaiting runtime confirmation.
    pub pending: bool,
    /// The running session could not restore the saved choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retained_choice_warning: Option<RetainedChoiceWarningView>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RetainedChoiceWarningView {
    ModelAndEffort,
    Effort,
}

impl From<RetainedChoiceWarning> for RetainedChoiceWarningView {
    fn from(warning: RetainedChoiceWarning) -> Self {
        match warning {
            RetainedChoiceWarning::ModelAndEffort => Self::ModelAndEffort,
            RetainedChoiceWarning::Effort => Self::Effort,
        }
    }
}

impl TryFrom<UpdateAgentSettingsRequest> for AgentSettings {
    type Error = InstanceProblem;
    fn try_from(value: UpdateAgentSettingsRequest) -> Result<Self, Self::Error> {
        let settings = Self {
            system_prompt: None,
            model: value.model,
            reasoning_effort: match value.reasoning_effort.as_str() {
                "minimal" => ThinkingEffort::Minimal,
                "low" => ThinkingEffort::Low,
                "medium" => ThinkingEffort::Medium,
                "high" => ThinkingEffort::High,
                "x_high" => ThinkingEffort::XHigh,
                _ => return Err(InstanceProblem::InvalidRequest),
            },
            permission_mode: match value.permission_mode.as_str() {
                "guarded" => PermissionLevel::Guarded,
                "autonomous" => PermissionLevel::Autonomous,
                _ => return Err(InstanceProblem::InvalidRequest),
            },
        };
        settings
            .validate()
            .map_err(|_| InstanceProblem::InvalidRequest)?;
        Ok(settings)
    }
}

impl From<Agent> for AgentSettingsView {
    fn from(agent: Agent) -> Self {
        let settings = agent.settings();
        Self {
            model: settings.model,
            reasoning_effort: match settings.reasoning_effort {
                ThinkingEffort::Minimal => "minimal",
                ThinkingEffort::Low => "low",
                ThinkingEffort::Medium => "medium",
                ThinkingEffort::High => "high",
                ThinkingEffort::XHigh => "x_high",
            }
            .into(),
            permission_mode: match settings.permission_mode {
                PermissionLevel::Guarded => "guarded",
                PermissionLevel::Autonomous => "autonomous",
            }
            .into(),
            pending: agent.settings_pending(),
            retained_choice_warning: None,
        }
    }
}

#[utoipa::path(get, operation_id = "read_agent_settings", path = "/api/v1/agents/{id}/settings", tag = "agents",
    params(("id" = String, Path)), responses((status = 200, body = AgentSettingsView),
    (status = 404, body = crate::rest::ProblemDocument)))]
pub(crate) async fn read(
    State(state): State<AgentRoutesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
) -> Result<
    (
        [(header::HeaderName, &'static str); 1],
        Json<AgentSettingsView>,
    ),
    InstanceProblem,
> {
    let id = AgentId(id);
    let read = if let Some(resource) = &resource {
        Some(
            state
                .reads
                .configuration_authorized(
                    &resource.context,
                    resource.credential.as_ref().map(DelegatedCredential::value),
                    &id,
                )
                .await?,
        )
    } else {
        None
    };
    let direct;
    let lineage = if let Some(read) = &read {
        &read.lineage
    } else {
        direct = state.reads.lineage(&caller, &id).await?;
        &direct
    };
    let mut view = AgentSettingsView::from(lineage.agent.clone());
    view.retained_choice_warning = state
        .reads
        .retained_choice_warning(lineage)
        .await?
        .map(Into::into);
    if let Some(read) = &read {
        state.reads.validate_configuration_read(read).await?;
    }
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(view)))
}

#[utoipa::path(patch, operation_id = "update_agent_settings", path = "/api/v1/agents/{id}/settings", tag = "agents",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header),
        ("Prefer" = Option<String>, Header, description = "Use cma-settings-reasons for the original write reason")),
    request_body = UpdateAgentSettingsRequest,
    responses((status = 200, body = AgentSettingsView),
    (status = 409, body = crate::rest::ProblemDocument)))]
pub(crate) async fn update(
    State(state): State<AgentRoutesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    key: IdempotencyKey,
    body: Result<RequestBody<UpdateAgentSettingsRequest>, BodyProblem>,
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
        format!("agent:settings:{id}"),
        body,
        move |body| async move {
            let settings = body.try_into()?;
            let agent = if let Some(resource) = resource {
                let authority = reads
                    .authorize_settings_update(
                        &resource.context,
                        resource.credential.as_ref().map(DelegatedCredential::value),
                        &AgentId(id),
                        &settings,
                    )
                    .await?;
                service
                    .update_settings_authorized(&authority)
                    .await
                    .map_err(|error| operation_problem(error, reason_requested))?
            } else {
                service
                    .update_settings(&operation_caller, &AgentId(id), settings)
                    .await
                    .map_err(|error| operation_problem(error, reason_requested))?
            };
            Ok(Json(AgentSettingsView::from(agent)).into_response())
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

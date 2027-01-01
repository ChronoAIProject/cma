//! Shared service composition for Agent conversation projections.

use std::sync::Arc;

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use cma_conversation_service::AgentOperationService;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    pub use cma_conversation_service::AgentOperationService;
}

use cma_conversation_service::agent_command_service::AgentCommandService;
use layer2_core::sandbox::{
    AgentContextError, AgentContextService, AgentEventStreamAuthorization, AgentLiveFragmentKind,
    AgentLiveSubscription, AgentReadError, AgentReadService, AgentUpdateRecorder,
};

use crate::rest::instance_problem::InstanceProblem;
use crate::rest::{problem_document, problem_response};

#[cfg(test)]
#[path = "conversation_checkpoint_tests.rs"]
mod checkpoint_tests;

#[path = "conversation/commands.rs"]
pub mod commands;

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[allow(dead_code)]
#[serde(deny_unknown_fields)]
pub struct AnswerContextRequest {
    pub turn_sequence: u64,
    pub answer_sequence: u64,
}

#[cfg(test)]
#[path = "conversation/command_test_support.rs"]
pub(crate) mod command_test_support;

#[cfg(test)]
#[path = "conversation/commands_tests.rs"]
mod commands_tests;

#[derive(Clone)]
pub struct AgentConversationState {
    pub agent_page_origin: crate::agent_page::AgentPageOrigin,
    pub reads: Arc<AgentReadService>,
    #[cfg(test)]
    pub operations: Arc<AgentOperationService>,
    pub context: Arc<AgentContextService>,
    pub commands: Option<Arc<AgentCommandService>>,
    updates: Option<Arc<dyn AgentUpdateRecorder>>,
    pub bounded_replay: bool,
}

impl AgentConversationState {
    pub fn new(
        agent_page_origin: crate::agent_page::AgentPageOrigin,
        reads: Arc<AgentReadService>,
        _operations: Arc<AgentOperationService>,
        context: Arc<AgentContextService>,
    ) -> Self {
        Self {
            agent_page_origin,
            reads,
            #[cfg(test)]
            operations: _operations,
            context,
            updates: None,
            commands: None,
            bounded_replay: false,
        }
    }

    pub fn with_bounded_replay(mut self, enabled: bool) -> Self {
        self.bounded_replay = enabled;
        self
    }

    pub fn with_commands(mut self, commands: Arc<AgentCommandService>) -> Self {
        self.commands = Some(commands);
        self
    }

    pub fn with_updates(mut self, updates: Arc<dyn AgentUpdateRecorder>) -> Self {
        self.updates = Some(updates);
        self
    }

    pub async fn watch(
        &self,
        id: &layer2_core::AgentId,
    ) -> Result<Option<AgentLiveSubscription>, Response> {
        match &self.updates {
            Some(updates) => updates.admit_live(id).await.map_err(live_failure),
            None => Ok(None),
        }
    }

    pub async fn watch_control(
        &self,
        id: &layer2_core::AgentId,
    ) -> Result<Option<AgentLiveSubscription>, Response> {
        match &self.updates {
            Some(updates) => match updates.admit_live(id).await {
                // Approval responses must reach admitted work even when new
                // observers cannot fit. The response still replays durable events.
                Err(layer2_core::sandbox::AgentLiveError::Capacity) => Ok(None),
                result => result.map_err(live_failure),
            },
            None => Ok(None),
        }
    }

    pub fn watch_head(
        &self,
        id: &layer2_core::AgentId,
    ) -> Option<layer2_core::sandbox::AgentHeadSubscription> {
        self.updates.as_ref()?.subscribe_head(id)
    }

    pub fn has_live_updates(&self) -> bool {
        self.updates.is_some()
    }
}

pub enum LiveAudience<'a> {
    Resource(&'a AgentEventStreamAuthorization),
    /// Only after the existing personal read has established ownership.
    VerifiedPersonalRead,
}

// Thought is private to the personal owner even when history can be shared.
pub fn may_release_live_event(
    audience: LiveAudience<'_>,
    kind: Option<AgentLiveFragmentKind>,
) -> bool {
    let personal_owner = match audience {
        LiveAudience::Resource(authorization) => authorization.is_personal_owner(),
        LiveAudience::VerifiedPersonalRead => true,
    };
    crate::live_event_allowed(kind == Some(AgentLiveFragmentKind::Thought), personal_owner)
}

pub fn failure(status: StatusCode, code: &str, detail: &str) -> Response {
    problem_response(
        status,
        problem_document(status, &code.replace('_', "-"), detail, code),
    )
}

pub fn read_failure(error: AgentReadError, missing: &str) -> Response {
    match error {
        AgentReadError::NotFound => failure(
            StatusCode::NOT_FOUND,
            missing,
            "The Agent is not available to this caller.",
        ),
        other => InstanceProblem::from(other).into_response(),
    }
}

pub fn context_failure(error: AgentContextError) -> Response {
    match error {
        AgentContextError::Forbidden => InstanceProblem::Forbidden.into_response(),
        AgentContextError::SandboxRequired => failure(
            StatusCode::FORBIDDEN,
            "sandbox_required",
            "An owned Sandbox is required; this caller cannot create a default Sandbox.",
        ),
        AgentContextError::InvalidOverride => failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_context_override",
            "Context overrides must name usable resources owned by this caller.",
        ),
        AgentContextError::AdmissionTimeout => failure(
            StatusCode::GATEWAY_TIMEOUT,
            "provisioning_timeout",
            "The context did not become ready within the ten-minute admission bound.",
        ),
        AgentContextError::NotReady => InstanceProblem::AgentNotReady.into_response(),
        AgentContextError::CheckpointInProgress => {
            InstanceProblem::CheckpointInProgress.into_response()
        }
        AgentContextError::Agent(error) => InstanceProblem::from_create(error).into_response(),
        AgentContextError::Sandbox(error) => {
            crate::rest::instances_problem::HierarchyProblem::sandbox(error).into_response()
        }
        AgentContextError::Workspace(error) => {
            crate::rest::instances_problem::HierarchyProblem::workspace(error).into_response()
        }
        AgentContextError::Lifecycle(error) => {
            crate::rest::instances_problem::HierarchyProblem::sandbox_lifecycle(error)
                .into_response()
        }
        AgentContextError::Unavailable => InstanceProblem::Unavailable.into_response(),
    }
}

pub fn live_failure(error: layer2_core::sandbox::AgentLiveError) -> Response {
    use axum::response::IntoResponse;
    match error {
        layer2_core::sandbox::AgentLiveError::Capacity => {
            crate::rest::HttpProblem::RelayObserverCapacityExhausted.into_response()
        }
        layer2_core::sandbox::AgentLiveError::Unavailable => {
            let mut response = failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_owner_unavailable",
                "The Agent observation owner is temporarily unavailable.",
            );
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, "1".parse().unwrap());
            response
        }
    }
}

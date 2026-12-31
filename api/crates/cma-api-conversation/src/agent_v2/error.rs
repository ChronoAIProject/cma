use crate::replay_rules::{
    agent_http, agent_problem, agent_read_refusal, AgentReadFault, AgentRefusal,
};
use axum::{http::StatusCode, response::Response};
use layer2_core::resource_access::{
    AccessError, MembershipError, ResourceAccessError, ResourceAccessStoreError,
};
use layer2_core::sandbox::{AgentLiveError, AgentReadError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Error {
    Live(layer2_core::sandbox::AgentLiveError),
    Query,
    Cursor,
    Incarnation,
    BeyondHead,
    History,
    Unavailable,
    Missing,
    ExternalApprovalCapability,
}
impl Error {
    // formal: no decision — Preserve the precise public error variant from the reader.
    fn refusal(self) -> AgentRefusal {
        match self {
            Self::Live(AgentLiveError::Capacity) => AgentRefusal::LiveCapacity,
            Self::Live(AgentLiveError::Unavailable) => AgentRefusal::LiveUnavailable,
            Self::Query => AgentRefusal::Query,
            Self::Cursor => AgentRefusal::Cursor,
            Self::Incarnation => AgentRefusal::Incarnation,
            Self::BeyondHead => AgentRefusal::BeyondHead,
            Self::History => AgentRefusal::History,
            Self::Unavailable => AgentRefusal::Unavailable,
            Self::Missing => AgentRefusal::Missing,
            Self::ExternalApprovalCapability => AgentRefusal::ExternalApprovalCapability,
        }
    }

    // formal: core — Use the public code for the original event error. | replay_rules::agent_problem
    pub fn code(self) -> &'static str {
        agent_problem(self.refusal()).0
    }

    // formal: core — Use the public guidance for the original event error. | replay_rules::agent_problem
    pub fn message(self) -> &'static str {
        agent_problem(self.refusal()).1
    }

    // formal: core — Preserve the relay-specific response and the selected Agent event status. | replay_rules::agent_http
    pub fn response(self) -> Response {
        let Some(status) = agent_http(self.refusal()) else {
            let Self::Live(error) = self else {
                unreachable!("only live observer errors use the relay response");
            };
            return crate::conversation::live_failure(error);
        };
        let status = StatusCode::from_u16(status).expect("fixed Agent event status");
        crate::conversation::failure(status, self.code(), self.message())
    }
}

impl From<AgentRefusal> for Error {
    // formal: no decision — Carry the selected public refusal into the Agent event response.
    fn from(value: AgentRefusal) -> Self {
        match value {
            AgentRefusal::LiveCapacity => Self::Live(AgentLiveError::Capacity),
            AgentRefusal::LiveUnavailable => Self::Live(AgentLiveError::Unavailable),
            AgentRefusal::Query => Self::Query,
            AgentRefusal::Cursor => Self::Cursor,
            AgentRefusal::Incarnation => Self::Incarnation,
            AgentRefusal::BeyondHead => Self::BeyondHead,
            AgentRefusal::History => Self::History,
            AgentRefusal::Unavailable => Self::Unavailable,
            AgentRefusal::Missing => Self::Missing,
            AgentRefusal::ExternalApprovalCapability => Self::ExternalApprovalCapability,
        }
    }
}

impl From<AgentReadError> for Error {
    // formal: core — Conceal unauthorized resources and retain distinct history and position failures. | replay_rules::agent_read_refusal
    fn from(value: AgentReadError) -> Self {
        let fault = match value {
            AgentReadError::NotFound => AgentReadFault::Missing,
            AgentReadError::Forbidden => AgentReadFault::Forbidden,
            AgentReadError::Access(ResourceAccessError::Access(AccessError::NotFound)) => {
                AgentReadFault::AccessMissing
            }
            AgentReadError::Access(ResourceAccessError::Access(AccessError::Forbidden)) => {
                AgentReadFault::AccessDenied
            }
            AgentReadError::Access(ResourceAccessError::Access(
                AccessError::UnsafeInteractiveShare,
            )) => AgentReadFault::UnsafeShare,
            AgentReadError::Access(ResourceAccessError::Store(
                ResourceAccessStoreError::NotFound,
            )) => AgentReadFault::StoreMissing,
            AgentReadError::Access(ResourceAccessError::Membership(MembershipError::NotMember)) => {
                AgentReadFault::NotMember
            }
            AgentReadError::Corrupt(_) => AgentReadFault::Corrupt,
            AgentReadError::InvalidPage => AgentReadFault::InvalidPage,
            _ => AgentReadFault::Other,
        };
        agent_read_refusal(fault).into()
    }
}

//! Agent Manager MCP composition.

use std::sync::Arc;

use axum::Router;
use cma_api_rest::{InterfaceProfile, Operation};
use layer2_core::{
    document_artifacts::DocumentService,
    guild_shares::work::GuildQuestionTool,
    sandbox::{
        agent_access_tool::{AgentAccessToolAdmission, AgentAccessToolAuthenticator},
        answer_deliverables::AnswerDeliverableService,
    },
};

pub use crate::mcp::{ComputerRecoveryTools, McpInterface};

use super::TOOL_PROBLEMS;

impl InterfaceProfile for McpInterface {
    // formal: no decision — Return the fixed mcp profile identifier.
    fn interface_id(&self) -> &'static str {
        "mcp"
    }

    // formal: no decision — Return the profile's static operation list.
    fn operations(&self) -> &'static [Operation] {
        &[]
    }
}

// formal: no decision — Forward the fixed public problem renderer to the MCP route builder.
pub fn router() -> Router {
    crate::mcp::router(TOOL_PROBLEMS)
}

// formal: no decision — Forward the supplied service ports in order with the fixed HTTP problem renderer.
pub fn agent_access_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
) -> Router {
    crate::mcp::agent_access_router(TOOL_PROBLEMS, auth, admission)
}

// formal: no decision — Forward the supplied service ports in order with the fixed HTTP problem renderer.
pub fn agent_tools_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<DocumentService>>,
    public_origin: &str,
) -> Router {
    crate::mcp::agent_tools_router(TOOL_PROBLEMS, auth, admission, documents, public_origin)
}

// formal: no decision — Forward the supplied service ports in order with the fixed HTTP problem renderer.
pub fn agent_delivery_tools_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<DocumentService>>,
    deliverables: Option<Arc<AnswerDeliverableService>>,
    public_origin: &str,
) -> Router {
    crate::mcp::agent_delivery_tools_router(
        TOOL_PROBLEMS,
        auth,
        admission,
        documents,
        deliverables,
        public_origin,
    )
}

// formal: no decision — Forward the supplied service ports in order with the fixed HTTP problem renderer.
pub fn agent_platform_tools_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<DocumentService>>,
    deliverables: Option<Arc<AnswerDeliverableService>>,
    public_origin: &str,
    computer_recovery: Option<ComputerRecoveryTools>,
    questions: Option<Arc<dyn GuildQuestionTool>>,
) -> Router {
    crate::mcp::agent_platform_tools_router(
        TOOL_PROBLEMS,
        auth,
        admission,
        documents,
        deliverables,
        public_origin,
        computer_recovery,
        questions,
    )
}

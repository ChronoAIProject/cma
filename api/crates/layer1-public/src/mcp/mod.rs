//! Agent Manager MCP composition.

use std::sync::Arc;

use axum::Router;
use layer2_core::{
    document_artifacts::DocumentService,
    guild_shares::work::{GuildQuestionTool, GuildValuesTool},
    sandbox::{
        agent_access_tool::{AgentAccessToolAdmission, AgentAccessToolAuthenticator},
        answer_deliverables::AnswerDeliverableService,
    },
};

pub use cma_api_tools::mcp::ComputerRecoveryTools;

/// MCP profile used by the Agent Manager composition.
pub struct McpInterface;

use crate::{InterfaceProfile, Operation, TOOL_PROBLEMS};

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

pub fn router() -> Router {
    cma_api_tools::mcp::router(TOOL_PROBLEMS)
}

pub fn agent_access_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
) -> Router {
    cma_api_tools::mcp::agent_access_router(TOOL_PROBLEMS, auth, admission)
}

pub fn agent_tools_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<DocumentService>>,
    public_origin: &str,
) -> Router {
    cma_api_tools::mcp::agent_tools_router(TOOL_PROBLEMS, auth, admission, documents, public_origin)
}

pub fn agent_delivery_tools_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<DocumentService>>,
    deliverables: Option<Arc<AnswerDeliverableService>>,
    public_origin: &str,
) -> Router {
    cma_api_tools::mcp::agent_delivery_tools_router(
        TOOL_PROBLEMS,
        auth,
        admission,
        documents,
        deliverables,
        public_origin,
    )
}

pub fn agent_platform_tools_router(
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<DocumentService>>,
    deliverables: Option<Arc<AnswerDeliverableService>>,
    public_origin: &str,
    computer_recovery: Option<ComputerRecoveryTools>,
    questions: Option<Arc<dyn GuildQuestionTool>>,
    values: Option<Arc<dyn GuildValuesTool>>,
) -> Router {
    cma_api_tools::mcp::agent_platform_tools_router(
        TOOL_PROBLEMS,
        auth,
        admission,
        documents,
        deliverables,
        public_origin,
        computer_recovery,
        questions,
        values,
    )
}

#[cfg(test)]
mod tests;

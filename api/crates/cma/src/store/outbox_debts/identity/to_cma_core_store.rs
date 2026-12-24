//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DebtResource {
    Sandbox(SandboxId),
    Workspace(WorkspaceId),
    Agent(AgentId),
}

impl DebtResource {
    pub(in super::super) fn id(&self) -> &str {
        match self {
            Self::Sandbox(id) => id.as_str(),
            Self::Workspace(id) => id.as_str(),
            Self::Agent(id) => id.as_str(),
        }
    }
}

impl DebtResource {
    pub(super) fn kind(&self) -> &'static str {
        match self {
            Self::Sandbox(_) => "sandbox",
            Self::Workspace(_) => "workspace",
            Self::Agent(_) => "agent",
        }
    }
}

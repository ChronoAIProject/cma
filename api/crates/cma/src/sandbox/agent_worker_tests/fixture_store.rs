use layer2_core::resource_access::ResourceShareStore;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::sandbox::store::{
    AgentLifecycleStore, AgentReadStore, AgentServiceStore, SandboxServiceStore,
    WorkspaceServiceStore,
};
use cma_conversation_service::AgentOperationStore;

/// Keep lifecycle and public conformance fixtures on the same real store contract.
pub(super) trait FixtureStore:
    AgentLifecycleStore
    + AgentReadStore
    + AgentServiceStore
    + AgentOperationStore
    + SandboxServiceStore
    + WorkspaceServiceStore
    + ResourceShareStore
    + AgentCommandWorkerStore
    + 'static
{
}

impl<T> FixtureStore for T where
    T: AgentLifecycleStore
        + AgentReadStore
        + AgentServiceStore
        + AgentOperationStore
        + SandboxServiceStore
        + WorkspaceServiceStore
        + ResourceShareStore
        + AgentCommandWorkerStore
        + 'static
{
}

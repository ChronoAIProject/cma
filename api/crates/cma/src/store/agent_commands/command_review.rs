use layer2_core::{
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLedgerError},
        store::Page,
    },
    AgentId, SubjectId,
};

use super::MongoSandboxStore;

#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_commands::command_review::INDEX;
pub(in crate::store) use cma_core_store::agent_commands::command_review::{index, startup_index};

pub(super) async fn page(
    store: &MongoSandboxStore,
    agent: &AgentId,
    owner: &SubjectId,
    after: u64,
    limit: usize,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    store
        .core()
        .owner_command_review_page(agent, owner, after, limit)
        .await
}

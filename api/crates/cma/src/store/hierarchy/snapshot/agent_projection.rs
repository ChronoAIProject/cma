//! Keep the application complete-Agent decoder for full snapshot queries.
use super::*;
use layer2_core::sandbox::Agent;

pub(super) use cma_core_store::snapshot_agent_projection::{AgentReader, Projected};

pub(super) struct Complete;
impl AgentReader for Complete {
    type Record = Agent;
    fn projection() -> Option<Document> {
        None
    }
    fn read(document: &Document) -> Result<Agent, SandboxStoreError> {
        read_agent(document)
    }
    fn id(record: &Agent) -> &str {
        record.id.as_str()
    }
}

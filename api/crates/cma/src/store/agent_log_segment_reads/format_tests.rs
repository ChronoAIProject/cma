use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_core_store::agent_log_segment_reads::snapshot_format;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::ClientSession;

pub(in crate::store) async fn is_segmented(
    store: &MongoSandboxStore,
    expected: &Agent,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let (agent, segmented) = snapshot_format(store.logs(), expected, session).await?;
    if agent != *expected {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(segmented)
}

//! Runtime retirement cannot erase segmented source or its ownership lineage.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_storage::retention_required;
use mongodb::ClientSession;

use super::{collection_lookup::collection, log_store::agent_database, COLLECTIONS};

// formal: core — Keep the runtime while a segmented Agent or one of its records remains. | MongoDB driver | Read the original handles on the same session in the order of the inventory. | agent_log_storage::retention_plan::first_sidecar
pub async fn required<A, P>(
    store: AgentLogs<'_, A, P>,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    retention_required(
        store.agents,
        COLLECTIONS,
        super::writer_gate::COLLECTION,
        |name| collection(store.segments, name, || agent_database(store)),
        sandbox_id,
        session,
    )
    .await
}

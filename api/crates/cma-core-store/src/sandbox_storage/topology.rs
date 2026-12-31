use super::record_rules::topology_prefix;
use cma_kit_mongo::topology::{self, TopologyError};
use layer2_core::StoreError;
use mongodb::Database;

// formal: blocked — Ask the server for its topology and report every failure as unavailable. | MongoDB command | Decided by cma_kit_mongo::topology::check::check_transaction_server. unavailable_topology writes the text. | sandbox_records::an_unasked_server_is_described
pub async fn require_transaction_topology(database: &Database) -> Result<(), StoreError> {
    topology::require_transaction_topology_with_standalone_message(
        database,
        "sandbox-model transactions require a replica set or mongos",
    )
    .await
    .map_err(unavailable_topology)
}

// formal: core — A refusal keeps the text of the Mongo Kit. A failed command names what was asked. | MongoDB error text | The driver text is written unchanged. | sandbox_storage::record_rules::topology_prefix
pub fn unavailable_topology(error: TopologyError) -> StoreError {
    let (answered, detail) = match error {
        TopologyError::Query(error) => (false, error.to_string()),
        TopologyError::Unsupported(detail) => (true, detail),
    };
    let prefix = topology_prefix(answered);
    StoreError::Unavailable(format!("{prefix}{detail}"))
}

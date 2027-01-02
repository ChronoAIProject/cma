//! MongoDB driver conventions shared by Agent Manager persistence adapters.

pub use cma_kit_mongo::{guarded, guarded_update};

pub use cma_kit_mongo::{majority_collection, record_bson, signed, unsigned};

/// MongoDB transaction topology checks used by existing Agent Manager persistence adapters.
pub mod topology {
    use mongodb::Database;

    pub use cma_kit_mongo::topology::TopologyError;

    // formal: no decision — Forward the database and the storage diagnostic.
    pub fn require_transaction_topology(
        database: &Database,
    ) -> impl std::future::Future<Output = Result<(), TopologyError>> + Send + '_ {
        cma_kit_mongo::topology::require_transaction_topology_with_standalone_message(
            database,
            "sandbox-model transactions require a replica set or mongos",
        )
    }
}

/// Transaction mechanics used by existing Agent Manager persistence adapters.
pub mod transactions {
    pub use cma_kit_mongo::transactions::{
        commit_with, is_confirmed_body_retry, is_duplicate_key, is_transient, CommitFailure,
        CommitOperation, CommitResolution,
    };
}

pub use cma_kit_mongo::{read_record, require_version};

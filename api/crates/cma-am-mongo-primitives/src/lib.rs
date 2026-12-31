//! MongoDB driver conventions shared by Agent Manager persistence adapters.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod guarded;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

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

use bson::{Bson, Document};
use serde::de::DeserializeOwned;

pub fn read_record<T: DeserializeOwned>(
    document: &Document,
    expected_version: i64,
) -> Result<T, String> {
    require_version(document, expected_version)?;
    let record = document
        .get("record")
        .cloned()
        .ok_or_else(|| "stored document has no aggregate record".to_string())?;
    bson::deserialize_from_bson(record).map_err(|error| error.to_string())
}

pub fn require_version(document: &Document, expected_version: i64) -> Result<(), String> {
    match document.get("document_schema_version") {
        Some(Bson::Int32(version)) if i64::from(*version) == expected_version => Ok(()),
        Some(Bson::Int64(version)) if *version == expected_version => Ok(()),
        Some(version) => Err(format!("unsupported document schema version {version}")),
        None => Err("stored document has no schema version".into()),
    }
}

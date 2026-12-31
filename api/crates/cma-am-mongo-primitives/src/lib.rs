//! MongoDB driver conventions shared by Agent Manager persistence adapters.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod guarded;
mod guarded_error_rules;
mod topology_rules;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub use cma_kit_mongo::{majority_collection, record_bson, signed, unsigned};

/// MongoDB transaction topology checks used by existing Agent Manager persistence adapters.
pub mod topology {
    use crate::topology_rules::standalone_diagnostic;
    use mongodb::Database;

    pub use cma_kit_mongo::topology::TopologyError;

    // formal: core — Query the original database with the proved legacy standalone diagnostic. | MongoDB boundary | Kit Mongo performs the hello command and preserves the query error. | topology_rules::standalone_diagnostic
    pub fn require_transaction_topology(
        database: &Database,
    ) -> impl std::future::Future<Output = Result<(), TopologyError>> + Send + '_ {
        cma_kit_mongo::topology::require_transaction_topology_with_standalone_message(
            database,
            standalone_diagnostic(),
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

#[path = "record_rules.rs"]
pub(crate) mod record_rules;

// formal: core — Authorize decoding by the schema version, then preserve the decoder result or missing-record error. | BSON boundary | BSON Document and serde::de::DeserializeOwned | record_rules::record_version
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

// formal: core — Project the BSON schema version and preserve its original diagnostic. | BSON boundary | BSON Document, Bson variants and Display | record_rules::record_version
pub fn require_version(document: &Document, expected_version: i64) -> Result<(), String> {
    use record_rules::StoredRecordVersion;

    let observed = match document.get("document_schema_version") {
        Some(Bson::Int32(version)) => StoredRecordVersion::Int32(*version),
        Some(Bson::Int64(version)) => StoredRecordVersion::Int64(*version),
        Some(version) => StoredRecordVersion::Other(version),
        None => StoredRecordVersion::Missing,
    };
    record_rules::record_version(observed, expected_version).map_err(|version| match version {
        StoredRecordVersion::Missing => "stored document has no schema version".into(),
        StoredRecordVersion::Int32(found) => {
            format!("unsupported document schema version {}", Bson::Int32(found))
        }
        StoredRecordVersion::Int64(found) => {
            format!("unsupported document schema version {}", Bson::Int64(found))
        }
        StoredRecordVersion::Other(found) => format!("unsupported document schema version {found}"),
    })
}

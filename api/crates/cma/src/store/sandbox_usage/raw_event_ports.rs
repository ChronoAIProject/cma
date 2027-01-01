//! Bind the allocation event decoder to the existing CMA BSON schema.

use super::super::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;
use layer2_core::{sandbox::store::SandboxStoreError, sandbox_usage::UsageEvent};
use mongodb::bson::RawDocument;

#[cfg(test)]
use mongodb::bson;

// formal: blocked — MongoDB RawDocument supplies the borrowed BSON, and the adapter maps the Usage raw_allocation_identity refusal to the existing store error. | allocation_raw_event_preserves_versions_integer_precision_and_billing_metadata
pub(in crate::store) fn read(document: &RawDocument) -> Result<UsageEvent, SandboxStoreError> {
    cma_usage::raw_allocation_event::read(document, DOCUMENT_SCHEMA_VERSION)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

#[cfg(test)]
#[path = "raw_event/tests.rs"]
mod tests;

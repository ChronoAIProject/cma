//! Application settings and startup diagnostics for the Usage compatibility reader.
use layer2_core::StoreError;
use mongodb::Database;

pub(in crate::store) use cma_usage::billing_authority_format as format_v1;
pub(in crate::store) use cma_usage::billing_authority_format::exclude_known_envelopes;

// formal: core — Supply the original settings collection and startup driver diagnostic. | billing_authority::AuthorityObservation::require_legacy_compatible
pub(in crate::store) async fn require_legacy_compatible(database: &Database) -> Result<(), StoreError> {
    format_v1::require_legacy_compatible(
        database,
        super::settings::SETTINGS,
        crate::startup::observe_mongo_startup_error,
    )
    .await
}

#[cfg(test)]
use mongodb::bson::{doc, Document};
#[cfg(test)]
use std::time::Duration;

#[cfg(test)]
mod mongo_tests;
#[cfg(test)]
mod tests;

//! Versioned segmented log readers and gated atomic publication.
pub(in crate::store) mod active_proof;
pub(in crate::store) mod admission;
pub(in crate::store) mod audit;
pub(in crate::store) mod audit_command;
pub(in crate::store) mod capture;
#[cfg(test)]
mod codec_tests;
mod collections;
pub(in crate::store) mod command;
pub(in crate::store) mod command_evidence;
pub(in crate::store) mod command_worker;
pub(in crate::store) mod conversation;
pub(in crate::store) mod current_publication;
mod telemetry;
pub(in crate::store) mod terminal;
use cma_core_store::agent_log_segments::{corrupt, digest, required_nullable, MAX_SEAL_BYTES};
pub(in crate::store) mod ordinary;
pub(in crate::store) mod projection;
pub(in crate::store) mod publication;
mod reads;
pub(in crate::store) mod retention;
pub(in crate::store) mod schema;
pub(in crate::store) mod source_keys;
pub(crate) mod startup_failure;
pub(crate) mod transaction_scope;
pub(in crate::store) mod writer_admission;
pub(in crate::store) mod writer_bootstrap;
pub(in crate::store) mod writer_commit;
pub(in crate::store) mod writer_control;
pub(in crate::store) mod writer_gate;
pub(in crate::store) mod writer_plan;
pub(in crate::store) mod writer_projection;
pub(in crate::store) mod writer_reconcile;

pub(in crate::store) use cma_core_store::agent_log_segments::{
    incarnation, incarnation_fields, read_format, require_agent_version, valid_digest,
    validate_identity, Head, Seal, SegmentCollections, AUDITS, EVIDENCE, FORMAT, HEADS, MAX_BYTES,
    MAX_ENTRIES, MAX_SEQUENCE, MIGRATION, PROJECTIONS, PUBLICATIONS, READER, SEGMENTS,
};
pub(in crate::store) use reads::{
    read_head, retained_turn, verify_terminal_seal, visit_range, LogRange,
};

pub(in crate::store) const RECOVERY_WORK: &str = "agent_capacity_recovery_work";
pub(in crate::store) const COLLECTIONS: &[&str] = &[
    HEADS,
    SEGMENTS,
    PUBLICATIONS,
    PROJECTIONS,
    EVIDENCE,
    AUDITS,
    writer_gate::COLLECTION,
    writer_admission::COLLECTION,
    RECOVERY_WORK,
];
pub(in crate::store) async fn verify_startup(
    database: &mongodb::Database,
) -> Result<(), layer2_core::StoreError> {
    use crate::store::schema::floor_indexes::{any, Index};
    use layer2_core::StoreError;
    use mongodb::bson::doc;

    // Keep the original migration source byte-identical so deployed receipts
    // remain valid. Only the startup path needs the indexed legacy witness.
    let names = database
        .list_collection_names()
        .await
        .map_err(|error| StoreError::Unavailable(format!("Agent log segment schema: {error}")))?;
    let present = COLLECTIONS
        .iter()
        .filter(|name| names.iter().any(|n| n == **name))
        .count();
    let compatible = if present == 0 {
        !any(
            database,
            "agents",
            doc! {"document_schema_version": 2_i64},
            Index::Versions,
        )
        .await?
    } else {
        present == COLLECTIONS.len() && schema::pending_count(database).await? == 0
    };
    if compatible {
        Ok(())
    } else {
        Err(StoreError::Malformed("Agent log segment DDL is absent, partial or incompatible; run the reviewed additive migration".into()))
    }
}

#[cfg(test)]
pub(in crate::store) mod mongo_tests;

#[cfg(test)]
mod durable_control_fixture;

//! Database-handle operations for retained Agent log and audit evidence.

use futures_util::TryStreamExt;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection, Database,
};

use crate::{
    agent_log_reader_rules::{audit_batch_acknowledged, old_agent_for_sidecars, sidecar_field},
    agent_log_segments::{EVIDENCE, HEADS, PROJECTIONS},
};

/// Retain an Agent if its aggregate or any per-Agent segment sidecar carries
/// new-format evidence. The caller supplies its existing collection handles.
// formal: blocked — Read the aggregate and per-Agent sidecars in the supplied session. | BSON and MongoDB driver | agent_log_strand_c::sidecar_retention_probes_only_per_agent_collections
pub async fn retention_required(
    agents: &Collection<Document>,
    sidecars: &[&str],
    global_policy: &str,
    collection: impl Fn(&str) -> Collection<Document>,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    // Check both aggregate shapes so damaged projection fields cannot hide ownership.
    let mut cursor = agents
        .find(doc! { "$or": [
            { "sandbox_id": sandbox_id }, { "record.sandbox_id": sandbox_id },
        ]})
        .projection(doc! { "_id":1, "document_schema_version":1,
        "agent_log_format":1, "agent_log_incarnation":1, "agent_log_head_revision":1 })
        .batch_size(16)
        .session(&mut *session)
        .await?;
    loop {
        let Some(row) = cursor.stream(&mut *session).try_next().await? else {
            break;
        };
        // Pre-envelope records follow the legacy purge rule only without segment markers or sidecars.
        let legacy_version = matches!(
            row.get("document_schema_version"),
            None | Some(Bson::Int32(1) | Bson::Int64(1))
        );
        let has_markers = [
            "agent_log_format",
            "agent_log_incarnation",
            "agent_log_head_revision",
        ]
        .iter()
        .any(|key| row.contains_key(*key));
        let Some(agent_id) =
            old_agent_for_sidecars(legacy_version, has_markers, row.get_str("_id").ok())
        else {
            return Ok(true);
        };

        for name in sidecars {
            let Some(field) = sidecar_field(name, global_policy, HEADS, PROJECTIONS) else {
                continue;
            };
            let sidecar = collection(name);
            if sidecar
                .find_one(doc! { field:agent_id })
                .projection(doc! { "_id":1 })
                .session(&mut *session)
                .await?
                .is_some()
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Write a bounded audit batch in the caller's session after its progress fence.
// formal: blocked — Submit one ordered batch in the existing transaction. | MongoDB driver | audit_rebuilds_output_across_units_and_refuses_missing_completed_output
pub async fn write_audit_evidence(
    database: &Database,
    updates: Vec<Document>,
    session: &mut ClientSession,
) -> mongodb::error::Result<Document> {
    database
        .run_command(doc! { "update":EVIDENCE, "updates":updates, "ordered":true })
        .session(session)
        .await
}

/// Parse the update receipt before letting the enclosing transaction commit.
// formal: core — Accept only the expected count and a clean batch receipt. | BSON boundary | Read the original count and error fields. | agent_log_reader_rules::audit_batch_acknowledged
pub fn require_complete_audit_batch(
    reply: &Document,
    expected: usize,
) -> Result<(), SandboxStoreError> {
    let observed = match reply.get("n") {
        Some(Bson::Int32(count)) => i64::from(*count),
        Some(Bson::Int64(count)) => *count,
        _ => -1,
    };
    let no_errors = match reply.get("writeErrors") {
        None => true,
        Some(Bson::Array(errors)) => errors.is_empty(),
        _ => false,
    };
    if !audit_batch_acknowledged(
        observed,
        expected as i64,
        no_errors,
        reply.contains_key("writeConcernError"),
    ) {
        return Err(SandboxStoreError::Unavailable(
            "Audit evidence batch was not fully acknowledged; resume the same audit ID".into(),
        ));
    }
    Ok(())
}

//! Database-handle operations for retained Agent log and audit evidence.

use std::time::Duration;

use futures_util::TryStreamExt;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Bson, Document, RawDocumentBuf},
    options::{Collation, Hint, ReadConcern},
    ClientSession, Collection, Database,
};

use crate::{
    agent_log_reader_rules::{
        audit_batch_acknowledged, old_agent_for_sidecars, sidecar_field, PUBLICATION_WITNESS_ROWS,
    },
    agent_log_segments::{EVIDENCE, HEADS, MAX_ENTRIES, PROJECTIONS},
};

pub mod active_proof_record;
pub mod inactivity;
mod legacy_integrity;
pub mod publication_admission;
pub mod publication_cas;
pub mod publication_evidence;
pub mod publication_output;
pub mod publication_plan;
pub mod publication_projection;
pub mod publication_readback;
pub mod publication_receipt;
pub mod rollout_policy;
pub mod rollout_slots;
pub mod staged_evidence;
pub use legacy_integrity::{
    legacy_after_head_filter, parse_integrity, parse_semantic, write_legacy_quarantine,
    LegacyQuarantine, LogIntegrity, INTEGRITY_FIELD, INTEGRITY_FORMAT, INTEGRITY_HASH_BYTES,
    QUARANTINE_FIELD,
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

/// Read an Agent aggregate or original log row by stored identity.
// formal: blocked — Query the exact Agent identity with the caller's read concern. | MongoDB driver | Agent log snapshot tests
pub fn agent_log_document<'a>(
    source: &'a Collection<Document>,
    row_id: &str,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, Document> {
    let find = source.find_one(doc! { "_id": row_id });
    if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Legacy integrity can read just the identity when it needs an existence witness.
// formal: blocked — Project only the identity for existence checks. | MongoDB driver | Agent log integrity tests
pub fn legacy_integrity_point<'a>(
    source: &'a Collection<RawDocumentBuf>,
    filter: Document,
    id_only: bool,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, RawDocumentBuf> {
    let find = source.find_one(filter);
    let find = if id_only {
        find.projection(doc! { "_id": 1 })
    } else {
        find
    };
    if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Read at most one row beyond the validated segment bound for corruption detection.
// formal: blocked — Use the original ordered, indexed range and bounded reply batch. | MongoDB driver | Agent log range tests
pub fn segment_source_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    start: i64,
    end: i64,
    snapshot: bool,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    let find = source
        .find(doc! { "agent_id": agent_id, "seq": { "$gte": start, "$lte": end } })
        .sort(doc! { "seq": 1 })
        .hint(Hint::Name("agent_log_sequence".into()))
        .limit(MAX_ENTRIES + 1)
        // Bound both the number of rows per driver batch and Mongo's reply size.
        .batch_size(64);
    if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Under simple collation [id, id + NUL) contains exactly the supplied Agent identity.
// formal: blocked — Keep the binary key interval and the caller's qualified index. | BSON and MongoDB driver | Agent log source-key tests
pub fn malformed_source_key<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
    index: &str,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, Document> {
    source_presence(
        source
            .find_one(doc! { "agent_id": agent_id })
            .hint(Hint::Name(index.into()))
            .min(doc! { "agent_id": agent_id })
            .max(doc! { "agent_id": format!("{agent_id}\0") }),
        snapshot,
    )
}

/// An existence probe checks both sides of the captured Agent sequence domain.
// formal: blocked — Query only sequences below one or above the captured head. | BSON and MongoDB driver | Agent log source-bound tests
pub fn outside_source_range<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
    last_seq: i64,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, Document> {
    source_presence(
        source
            .find_one(doc! { "agent_id": agent_id, "$or": [
                { "seq": { "$lt": 1_i64 } }, { "seq": { "$gt": last_seq } },
            ] })
            .hint(Hint::Name("agent_log_sequence".into())),
        snapshot,
    )
}

// formal: blocked — Limit both source probes to a five-second existence check. | MongoDB driver | Agent log source-bound tests
fn source_presence(
    find: mongodb::action::FindOne<'_, Document>,
    snapshot: bool,
) -> mongodb::action::FindOne<'_, Document> {
    let find = find
        .collation(Collation::builder().locale("simple").build())
        .projection(doc! { "_id": 0, "found": { "$literal": true } })
        .max_time(Duration::from_secs(5));
    if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Preserve the supplied sorted point list as signed MongoDB sequence values.
/// The caller authorizes the list against its captured head before reading.
// formal: blocked — Encode the exact BSON Agent and point filter. | BSON | agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
pub fn captured_points_filter(agent_id: &str, sequences: &[u64]) -> Document {
    let signed = sequences.iter().map(|seq| *seq as i64).collect::<Vec<_>>();
    doc! { "agent_id": agent_id, "seq": { "$in": signed } }
}

/// Read captured source points in sequence order with one extra row for validation.
// formal: blocked — Submit the same bounded point query to the supplied collection. | BSON and MongoDB driver | Agent log point snapshot tests
pub fn captured_source_points(
    source: &Collection<RawDocumentBuf>,
    filter: Document,
    snapshot: bool,
) -> mongodb::action::Find<'_, RawDocumentBuf> {
    let find = source
        .find(filter)
        .sort(doc! { "seq": 1 })
        .limit(33)
        .batch_size(32);
    if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Read one raw preview record using the caller's size-guarded projection.
// formal: blocked — Preserve the optional hint, offset and sort in the snapshot. | BSON and MongoDB driver | Agent reply preview budget tests
pub fn preview_source_row(
    source: &Collection<RawDocumentBuf>,
    filter: Document,
    projection: Document,
    sort: Option<Document>,
    offset: u64,
    hint: Option<Hint>,
) -> mongodb::action::FindOne<'_, RawDocumentBuf> {
    let mut find = source
        .find_one(filter)
        .projection(projection)
        .read_concern(ReadConcern::snapshot());
    if let Some(hint) = hint {
        find = find.hint(hint);
    }
    if offset != 0 {
        find = find.skip(offset);
    }
    if let Some(sort) = sort {
        find = find.sort(sort);
    }
    find
}

/// Read one complete legacy history with a bounded sequence cursor.
// formal: blocked — Keep the Agent filter, sequence sort, row cap and caller-selected batch. | BSON and MongoDB driver | Agent log complete scan tests
pub fn legacy_source_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    limit: i64,
    batch: Option<u32>,
    snapshot: bool,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    let mut find = source
        .find(doc! { "agent_id": agent_id })
        .sort(doc! { "seq": 1 })
        .limit(limit);
    if let Some(batch) = batch {
        find = find.batch_size(batch);
    }
    if snapshot {
        find = find.read_concern(ReadConcern::snapshot());
    }
    find
}

/// Read the two newest witnesses covered by the captured publication head.
// formal: blocked — Preserve the original index, bound, order and driver deadline. | MongoDB driver | current_publication_uses_unique_head_lookup_and_refuses_index_drift_or_ambiguity
pub fn current_publication_rows<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
    incarnation: &str,
    revision: i64,
    index: &str,
) -> mongodb::action::Find<'a, Document> {
    source
        .find(doc! {
            "agent_id": agent_id,
            "incarnation": incarnation,
            "head_revision": { "$lte": revision },
        })
        .sort(doc! { "head_revision": -1 })
        .hint(Hint::Name(index.into()))
        .limit(-i64::from(PUBLICATION_WITNESS_ROWS))
        .batch_size(u32::from(PUBLICATION_WITNESS_ROWS))
        .max_time(Duration::from_millis(1000))
}

/// Use the same closed sequence interval for ordinary and budgeted tail reads.
// formal: blocked — Encode the exact original inclusive source range. | BSON | agent_log_strand_c::active_tail_requires_the_complete_range_and_measured_bytes
pub fn active_tail_source_filter(agent_id: &str, first: i64, last: i64) -> Document {
    doc! { "agent_id": agent_id, "seq": { "$gte": first, "$lte": last } }
}

/// Read active rows in sequence order with one extra row for validation.
// formal: blocked — Retain the caller's row limit, order, batch size and snapshot options. | MongoDB driver | segmented_capture_scans_active_once_and_points_scale_with_requested_source
pub fn active_tail_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    first: i64,
    last: i64,
    with_witness: i64,
    snapshot: bool,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    let find = source
        .find(active_tail_source_filter(agent_id, first, last))
        .sort(doc! { "seq": 1 })
        .limit(with_witness)
        .batch_size(64);
    if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Read one exact point in the captured log.
// formal: blocked — Preserve the original owner, sequence and read concern. | MongoDB driver | segmented_transaction_capture_requires_projection_and_binds_original_points
pub fn captured_log_point<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    seq: i64,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, RawDocumentBuf> {
    let find = source.find_one(doc! { "agent_id": agent_id, "seq": seq });
    if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

pub const ACTIVE_PROOFS: &str = "agent_log_active_proofs_v1";

/// Replace strictly older evidence for the same Agent and incarnation.
// formal: blocked — Encode the original two-branch Mongo revision fence. | BSON | agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
pub fn active_proof_filter(
    agent_id: &str,
    incarnation: &str,
    head_revision: i64,
    agent_revision: i64,
) -> Document {
    doc! {
        "_id": agent_id,
        "head.incarnation": incarnation,
        "$or": [
            { "head.revision": { "$lt": head_revision } },
            { "head.revision": head_revision, "agent_revision": { "$lt": agent_revision } },
        ],
    }
}

/// Apply the same upsert used for a prepared or carried certificate.
// formal: blocked — Preserve majority collection concerns and caller session. | MongoDB driver | active_proof_first_creation_and_erasure_share_an_identity
pub async fn write_active_proof(
    database: &Database,
    filter: Document,
    replacement: Document,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    cma_kit_mongo::majority_collection::<Document>(database, ACTIVE_PROOFS)
        .replace_one(filter, replacement)
        .upsert(true)
        .session(session)
        .await
}

/// Fence the exact prepared head with an unchanged replacement.
// formal: blocked — Match and replace the same head in the caller's session. | MongoDB driver | active_proof_first_creation_and_erasure_share_an_identity
pub async fn fence_prepared_active_head(
    heads: &Collection<Document>,
    canonical_head: Document,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    heads
        .replace_one(canonical_head.clone(), canonical_head)
        .session(session)
        .await
}

/// Fence the matching aggregate with a no-op update of its head revision.
// formal: blocked — Keep the Agent identity, incarnation and revisions in the original BSON fields. | BSON | agent_log_strand_c::prepared_active_proof_preserves_existing_evidence_and_the_aggregate_fence
pub fn prepared_active_agent_write(
    agent_id: &str,
    agent_revision: i64,
    incarnation: &str,
    head_revision: i64,
) -> (Document, Document) {
    (
        doc! {
            "_id": agent_id, "revision": agent_revision,
            "agent_log_incarnation": incarnation, "agent_log_head_revision": head_revision,
        },
        doc! { "$set": { "agent_log_head_revision": head_revision } },
    )
}

pub const AGENT_LOG_GATES: &str = "agent_log_gates";

/// Record admission against the exact enabled gate observed by the caller.
// formal: blocked — Advance the persisted fence in the caller's transaction. | MongoDB driver | real_capture_rollover_requires_finite_admission_and_survives_gate_close
pub async fn fence_agent_log_gate(
    database: &Database,
    gate: &str,
    revision: i64,
    admission_fence: i64,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    database
        .collection::<Document>(AGENT_LOG_GATES)
        .update_one(
            doc! {
                "_id": gate, "format_version": 1_i64, "revision": revision,
                "admission_fence": admission_fence, "policy.enabled": true,
            },
            doc! { "$inc": { "admission_fence": 1_i64 } },
        )
        .session(session)
        .await
}

/// Replace a gate only at its observed policy revision and admission fence.
// formal: blocked — Apply the original operator CAS in the caller's transaction. | MongoDB driver | real_capture_rollover_requires_finite_admission_and_survives_gate_close
pub async fn replace_agent_log_gate(
    database: &Database,
    gate: &str,
    revision: i64,
    admission_fence: i64,
    row: Document,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    database
        .collection::<Document>(AGENT_LOG_GATES)
        .replace_one(
            doc! {
                "_id": gate, "format_version": 1_i64, "revision": revision,
                "admission_fence": admission_fence,
            },
            row,
        )
        .session(session)
        .await
}

/// Insert the first policy so a competing creator encounters the original unique key.
// formal: blocked — Insert the complete initial gate document in the supplied session. | MongoDB driver | additive_control_schema_accepts_typed_records_and_refuses_shape_drift
pub async fn insert_agent_log_gate(
    database: &Database,
    row: Document,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::InsertOneResult> {
    database
        .collection::<Document>(AGENT_LOG_GATES)
        .insert_one(row)
        .session(session)
        .await
}

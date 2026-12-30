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
    agent_log_reader_rules::{audit_batch_acknowledged, PUBLICATION_WITNESS_ROWS},
    agent_log_segments::EVIDENCE,
};

pub mod inactivity;
mod legacy_integrity;
#[doc(hidden)]
pub mod legacy_integrity_rules;
pub mod publication_admission;
#[doc(hidden)]
pub mod read_plan;
#[doc(hidden)]
pub mod retention_plan;
pub mod rollout_slots;
pub mod staged_evidence;
pub use legacy_integrity::{
    legacy_after_head_filter, parse_integrity, parse_semantic, write_legacy_quarantine,
    LegacyQuarantine, LogIntegrity, INTEGRITY_FIELD, INTEGRITY_FORMAT, INTEGRITY_HASH_BYTES,
    QUARANTINE_FIELD,
};

/// Retain an Agent if its aggregate or any per-Agent segment sidecar carries
/// new-format evidence. The caller supplies its existing collection handles.
// formal: core — Retain the Agent on the first aggregate or per-Agent sidecar witness. | BSON and MongoDB driver | Encode the exact reads in the supplied session. | retention_plan::scan, retention_plan::probe_agent, retention_plan::next_sidecar
pub async fn retention_required(
    agents: &Collection<Document>,
    sidecars: &[&str],
    global_policy: &str,
    collection: impl Fn(&str) -> Collection<Document>,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    use retention_plan::{ObservedSchema, SidecarStep};

    let scan = retention_plan::scan(sandbox_id);
    let [owner, stored_owner] = scan.owners;
    let [format, incarnation, head_revision] = scan.markers;
    let mut cursor = agents
        .find(doc! { (scan.either): [{ owner: scan.sandbox }, { stored_owner: scan.sandbox }] })
        .projection(doc! {
            (scan.id): scan.include, (scan.schema): scan.include, format: scan.include,
            incarnation: scan.include, head_revision: scan.include,
        })
        .batch_size(scan.batch)
        .session(&mut *session)
        .await?;
    loop {
        let Some(row) = cursor.stream(&mut *session).try_next().await? else {
            break;
        };
        let schema = match row.get(scan.schema) {
            None => ObservedSchema::Missing,
            Some(Bson::Int32(version)) => ObservedSchema::Int32(*version),
            Some(Bson::Int64(version)) => ObservedSchema::Int64(*version),
            Some(_) => ObservedSchema::Other,
        };
        let markers = (
            row.contains_key(format),
            row.contains_key(incarnation),
            row.contains_key(head_revision),
        );
        let Some(agent_id) =
            retention_plan::probe_agent(schema, markers, row.get_str(scan.id).ok())
        else {
            return Ok(true);
        };
        let mut step = retention_plan::next_sidecar(sidecars, 0, global_policy, false);
        loop {
            match step {
                SidecarStep::Keep => return Ok(true),
                SidecarStep::Complete => break,
                SidecarStep::Probe {
                    collection: name,
                    field,
                    projection: (id, include),
                    next,
                } => {
                    let witness = collection(name)
                        .find_one(doc! { field: agent_id })
                        .projection(doc! { id: include })
                        .session(&mut *session)
                        .await?;
                    step = retention_plan::next_sidecar(
                        sidecars,
                        next,
                        global_policy,
                        witness.is_some(),
                    );
                }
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
// formal: core — Query the exact Agent identity with the supplied read concern. | MongoDB driver | Encode the resolved read plan. | read_plan::agent_point
pub fn agent_log_document<'a>(
    source: &'a Collection<Document>,
    row_id: &str,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, Document> {
    let plan = read_plan::agent_point(row_id, snapshot);
    let (key, id) = plan.identity;
    let find = source.find_one(doc! { key: id });
    if plan.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Legacy integrity can read just the identity when it needs an existence witness.
// formal: core — Project only the identity for existence checks. | MongoDB driver | Encode the resolved read plan. | read_plan::legacy_point
pub fn legacy_integrity_point<'a>(
    source: &'a Collection<RawDocumentBuf>,
    filter: Document,
    id_only: bool,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, RawDocumentBuf> {
    let plan = read_plan::legacy_point(filter, id_only, snapshot);
    let find = source.find_one(plan.filter);
    let find = if let Some((field, include)) = plan.projection {
        find.projection(doc! { field: include })
    } else {
        find
    };
    if plan.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Read at most one row beyond the validated segment bound for corruption detection.
// formal: core — Use the exact ordered, indexed range and bounded reply batch. | MongoDB driver | Encode the resolved read plan. | read_plan::segment_rows
pub fn segment_source_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    start: i64,
    end: i64,
    snapshot: bool,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    let plan = read_plan::segment_rows(agent_id, start, end, snapshot);
    let (identity_field, id) = plan.identity;
    let (lower, start) = plan.lower;
    let (upper, end) = plan.upper;
    let find = source
        .find(doc! { identity_field: id, (plan.sequence): { lower: start, upper: end } })
        .sort(doc! { (plan.sequence): plan.sort })
        .hint(Hint::Name(plan.index.into()))
        .limit(plan.limit)
        .batch_size(plan.batch);
    if plan.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Under simple collation [id, id + NUL) contains exactly the supplied Agent identity.
// formal: core — Keep the binary key interval and the caller's qualified index. | BSON and MongoDB driver | Append the plan suffix verbatim. | read_plan::source_key
pub fn malformed_source_key<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
    index: &str,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, Document> {
    let plan = read_plan::source_key(agent_id, index, snapshot);
    source_presence(
        source
            .find_one(doc! { (plan.field): plan.id })
            .hint(Hint::Name(plan.index.into()))
            .min(doc! { (plan.field): plan.id })
            .max(doc! { (plan.field): format!("{}{}", plan.id, plan.suffix) }),
        plan.presence,
    )
}

/// An existence probe checks both sides of the captured Agent sequence domain.
// formal: core — Query only sequences below one or above the captured head. | BSON and MongoDB driver | Encode both exact alternatives. | read_plan::outside_range
pub fn outside_source_range<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
    last_seq: i64,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, Document> {
    let plan = read_plan::outside_range(agent_id, last_seq, snapshot);
    let (identity_field, id) = plan.identity;
    let (below, lower) = plan.below;
    let (above, upper) = plan.above;
    source_presence(
        source
            .find_one(doc! { identity_field: id, (plan.either): [
                { (plan.sequence): { below: lower } }, { (plan.sequence): { above: upper } },
            ] })
            .hint(Hint::Name(plan.index.into())),
        plan.presence,
    )
}

// formal: core — Use a bounded existence projection under simple collation. | MongoDB driver | Encode the resolved read plan. | read_plan::presence
fn source_presence(
    find: mongodb::action::FindOne<'_, Document>,
    plan: read_plan::Presence,
) -> mongodb::action::FindOne<'_, Document> {
    let (omit_field, omit) = plan.omit;
    let (witness_field, literal, witness) = plan.witness;
    let find = find
        .collation(Collation::builder().locale(plan.collation_locale).build())
        .projection(doc! { omit_field: omit, witness_field: { literal: witness } })
        .max_time(Duration::from_secs(plan.timeout_seconds));
    if plan.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Read captured source points in sequence order with one extra row for validation.
// formal: core — Read captured points in ascending order with one extra row. | BSON and MongoDB driver | Encode the resolved read plan. | read_plan::captured_points
pub fn captured_source_points(
    source: &Collection<RawDocumentBuf>,
    filter: Document,
    snapshot: bool,
) -> mongodb::action::Find<'_, RawDocumentBuf> {
    let plan = read_plan::captured_points(filter, snapshot);
    let (sort_field, direction) = plan.sort;
    let mut find = source
        .find(plan.filter)
        .sort(doc! { sort_field: direction })
        .limit(plan.limit);
    if let Some(batch) = plan.batch {
        find = find.batch_size(batch);
    }
    if plan.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Read one raw preview record using the caller's size-guarded projection.
// formal: core — Preserve the optional hint, offset and sort in the snapshot. | BSON and MongoDB driver | Encode the resolved read plan. | read_plan::preview
pub fn preview_source_row(
    source: &Collection<RawDocumentBuf>,
    filter: Document,
    projection: Document,
    sort: Option<Document>,
    offset: u64,
    hint: Option<Hint>,
) -> mongodb::action::FindOne<'_, RawDocumentBuf> {
    let plan = read_plan::preview(filter, projection, sort, offset, hint);
    let mut find = source.find_one(plan.filter).projection(plan.projection);
    if plan.snapshot {
        find = find.read_concern(ReadConcern::snapshot());
    }
    if let Some(hint) = plan.hint {
        find = find.hint(hint);
    }
    if let Some(offset) = plan.skip {
        find = find.skip(offset);
    }
    if let Some(sort) = plan.sort {
        find = find.sort(sort);
    }
    find
}

/// Read one complete legacy history with a bounded sequence cursor.
// formal: core — Keep the Agent filter, sequence sort, row cap and caller-selected batch. | BSON and MongoDB driver | Encode the resolved read plan. | read_plan::legacy_scan
pub fn legacy_source_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    limit: i64,
    batch: Option<u32>,
    snapshot: bool,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    let plan = read_plan::legacy_scan(agent_id, limit, batch, snapshot);
    let (identity_field, id) = plan.filter;
    let (sort_field, direction) = plan.sort;
    let mut find = source
        .find(doc! { identity_field: id })
        .sort(doc! { sort_field: direction })
        .limit(plan.limit);
    if let Some(batch) = plan.batch {
        find = find.batch_size(batch);
    }
    if plan.snapshot {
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

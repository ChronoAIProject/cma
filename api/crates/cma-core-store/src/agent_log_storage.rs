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
    agent_log_reader_rules::{audit_reply_complete, ReplyCount, ReplyErrors},
    agent_log_segments::EVIDENCE,
};

pub mod activation_telemetry;
pub mod append;
pub mod append_readback;
pub mod appended_event;
pub mod complete_scan;
pub mod inactivity;
pub mod legacy_append;
mod legacy_integrity;
#[doc(hidden)]
pub mod legacy_integrity_rules;
pub mod legacy_proof;
pub mod metadata;
pub mod publication_admission;
#[doc(hidden)]
pub mod publication_read_plan;
#[doc(hidden)]
pub mod read_plan;
pub mod recovery;
#[doc(hidden)]
pub mod retention_plan;
pub mod rollout_slots;
pub mod scan;
pub mod scan_options;
pub mod scan_telemetry;
pub mod semantic_audit;
pub mod staged_evidence;
pub mod summary;
#[doc(hidden)]
pub mod write_plan;
#[doc(hidden)]
pub use legacy_integrity::stored_hash;
pub use legacy_integrity::{
    legacy_after_head_filter, parse_integrity, parse_semantic, write_legacy_quarantine,
    LegacyQuarantine, LogIntegrity, INTEGRITY_FIELD, INTEGRITY_FORMAT, INTEGRITY_HASH_BYTES,
    QUARANTINE_FIELD,
};
use retention_plan::ObservedSchema;
pub use write_plan::AGENT_LOG_GATES;

/// Retain an Agent if its aggregate or any per-Agent segment sidecar carries
/// new-format evidence. The caller supplies its existing collection handles.
// formal: core — Retain the Agent on the first aggregate or per-Agent sidecar witness. | BSON and MongoDB driver | Encode the exact reads in the supplied session and follow the sidecar plan of each Agent. | agent_log_storage::retention_plan::probe_agent
pub async fn retention_required(
    agents: &Collection<Document>,
    sidecars: &[&str],
    global_policy: &str,
    collection: impl Fn(&str) -> Collection<Document>,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    use retention_plan::SidecarStep;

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
        let schema = observed_schema(row.get(scan.schema));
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
        let mut step = retention_plan::first_sidecar(sidecars, global_policy);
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
// formal: blocked — Submit one ordered batch in the existing transaction. | MongoDB driver | Decided by agent_log_reader_rules::audit_reply_complete on the returned receipt. | agent_log_audit_unit::an_unanswered_log_write_is_never_an_acknowledgement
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
// formal: core — Accept only the expected count and a clean batch receipt. | BSON boundary | Read the count and the error fields by their type. | agent_log_reader_rules::audit_reply_complete
pub fn require_complete_audit_batch(
    reply: &Document,
    expected: usize,
) -> Result<(), SandboxStoreError> {
    if !audit_reply_complete(
        reply_count(reply.get("n")),
        expected,
        reply_errors(reply.get("writeErrors")),
        reply.contains_key("writeConcernError"),
    ) {
        return Err(SandboxStoreError::Unavailable(
            "Audit evidence batch was not fully acknowledged; resume the same audit ID".into(),
        ));
    }
    Ok(())
}

// formal: blocked — Name the count of a reply by its BSON type. | BSON value type | Decided by audit_reply_complete from this view. | agent_log_bson_views::an_audit_reply_keeps_the_type_of_its_count_and_errors
#[doc(hidden)]
pub fn reply_count(stored: Option<&Bson>) -> ReplyCount {
    match stored {
        None => ReplyCount::Missing,
        Some(Bson::Int32(count)) => ReplyCount::Int32(*count),
        Some(Bson::Int64(count)) => ReplyCount::Int64(*count),
        Some(_) => ReplyCount::Other,
    }
}

// formal: blocked — Name the write errors of a reply by their BSON type and count them. | BSON value type | Decided by audit_reply_complete from this view. | agent_log_bson_views::an_audit_reply_keeps_the_type_of_its_count_and_errors
#[doc(hidden)]
pub fn reply_errors(stored: Option<&Bson>) -> ReplyErrors {
    match stored {
        None => ReplyErrors::Missing,
        Some(Bson::Array(errors)) => ReplyErrors::List(errors.len()),
        Some(_) => ReplyErrors::Other,
    }
}

// formal: blocked — Name the stored schema version by its BSON type. | BSON value type | Decided by retention_plan::probe_agent from this view. | agent_log_bson_views::a_schema_version_keeps_its_type_and_value
#[doc(hidden)]
pub fn observed_schema(stored: Option<&Bson>) -> ObservedSchema {
    match stored {
        None => ObservedSchema::Missing,
        Some(Bson::Int32(version)) => ObservedSchema::Int32(*version),
        Some(Bson::Int64(version)) => ObservedSchema::Int64(*version),
        Some(_) => ObservedSchema::Other,
    }
}

/// Read an Agent aggregate or original log row by stored identity.
// formal: core — Query the exact Agent identity with the supplied read concern. | MongoDB driver | Encode the resolved read plan. | agent_log_storage::read_plan::agent_point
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
// formal: core — Project only the identity for existence checks. | MongoDB driver | Encode the resolved read plan. | agent_log_storage::read_plan::legacy_point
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
// formal: core — Use the exact ordered, indexed range and bounded reply batch. | MongoDB driver | Encode the resolved read plan. | agent_log_storage::read_plan::segment_rows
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
// formal: core — Keep the binary key interval and the caller's qualified index. | BSON and MongoDB driver | Append the plan suffix verbatim. | agent_log_storage::read_plan::source_key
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
// formal: core — Query only sequences below one or above the captured head. | BSON and MongoDB driver | Encode both exact alternatives. | agent_log_storage::read_plan::outside_range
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

// formal: no decision — Encode the collation, projection, time limit and snapshot concern that the presence plan names.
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
// formal: core — Read captured points in ascending order with one extra row. | BSON and MongoDB driver | Encode the resolved read plan. | agent_log_storage::read_plan::captured_points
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
// formal: core — Preserve the optional hint, offset and sort in the snapshot. | BSON and MongoDB driver | Encode the resolved read plan. | agent_log_storage::read_plan::preview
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
// formal: core — Keep the Agent filter, sequence sort, row cap and caller-selected batch. | BSON and MongoDB driver | Encode the resolved read plan. | agent_log_storage::read_plan::legacy_scan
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
// formal: core — Preserve the original index, bound, order and driver deadline. | MongoDB driver | Encode the supplied plan. | publication_read_plan::publication
pub fn current_publication_rows<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
    incarnation: &str,
    revision: i64,
    index: &str,
) -> mongodb::action::Find<'a, Document> {
    let plan = publication_read_plan::publication(agent_id, incarnation, revision, index);
    let (identity_field, identity) = plan.identity;
    let (incarnation_field, incarnation) = plan.incarnation;
    let (revision_field, comparison, revision) = plan.revision;
    source
        .find(doc! { identity_field: identity, incarnation_field: incarnation, revision_field: { comparison: revision } })
        .sort(doc! { revision_field: plan.direction })
        .hint(Hint::Name(plan.index.into()))
        .limit(plan.limit)
        .batch_size(plan.batch)
        .max_time(Duration::from_millis(plan.timeout_ms))
}

/// Use the same closed sequence interval for ordinary and budgeted tail reads.
// formal: core — Encode the exact original inclusive source range. | BSON | Use the same range in both tail paths. | agent_log_storage::publication_read_plan::tail_filter
pub fn active_tail_source_filter(agent_id: &str, first: i64, last: i64) -> Document {
    encode_tail_filter(publication_read_plan::tail_filter(agent_id, first, last))
}

fn encode_tail_filter(plan: publication_read_plan::TailFilter<'_>) -> Document {
    let (field, id) = plan.identity;
    let (lower, first) = plan.lower;
    let (upper, last) = plan.upper;
    doc! { field: id, (plan.sequence): { lower: first, upper: last } }
}

/// Read active rows in sequence order with one extra row for validation.
// formal: core — Retain the caller's row limit, order, batch size and snapshot options. | MongoDB driver | Encode the supplied plan. | agent_log_storage::publication_read_plan::active_tail
pub fn active_tail_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    first: i64,
    last: i64,
    with_witness: i64,
    snapshot: bool,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    let plan = publication_read_plan::active_tail(agent_id, first, last, with_witness, snapshot);
    let sequence = plan.filter.sequence;
    let find = source
        .find(encode_tail_filter(plan.filter))
        .sort(doc! { sequence: plan.order })
        .limit(plan.limit)
        .batch_size(plan.batch);
    if plan.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

/// Read one exact point in the captured log.
// formal: core — Preserve the original owner, sequence and read concern. | MongoDB driver | Encode the supplied plan. | agent_log_storage::publication_read_plan::captured_point
pub fn captured_log_point<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    seq: i64,
    snapshot: bool,
) -> mongodb::action::FindOne<'a, RawDocumentBuf> {
    let plan = publication_read_plan::captured_point(agent_id, seq, snapshot);
    let (id_field, id) = plan.identity;
    let (seq_field, seq) = plan.sequence;
    let find = source.find_one(doc! { id_field: id, seq_field: seq });
    if plan.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

pub const ACTIVE_PROOFS: &str = "agent_log_active_proofs_v1";

/// Replace strictly older evidence for the same Agent and incarnation.
// formal: core — Encode the original two-branch Mongo revision fence. | BSON | Encode the exact comparisons against the retained revisions. | agent_log_storage::write_plan::prior_proof
pub fn active_proof_filter(
    agent_id: &str,
    incarnation: &str,
    head_revision: i64,
    agent_revision: i64,
) -> Document {
    let plan = write_plan::prior_proof(agent_id, incarnation, head_revision, agent_revision);
    let (id_field, id) = plan.identity;
    let (incarnation_field, incarnation) = plan.incarnation;
    doc! { id_field: id, incarnation_field: incarnation, (plan.either): plan.branches.map(encode_prior_revision).to_vec() }
}

fn encode_prior_revision(branch: write_plan::PriorRevision) -> Document {
    match branch {
        write_plan::PriorRevision::EarlierHead {
            comparison,
            head: (field, revision),
        } => {
            doc! { field: { comparison: revision } }
        }
        write_plan::PriorRevision::SameHeadEarlierAgent {
            head: (head_field, head),
            comparison,
            agent: (agent_field, agent),
        } => doc! { head_field: head, agent_field: { comparison: agent } },
    }
}

/// Apply the same upsert used for a prepared or carried certificate.
// formal: blocked — Preserve majority collection concerns and caller session. | MongoDB driver | Decided by agent_log_reader_rules::active_proof_write_confirmed on the returned counts. | agent_log_audit_unit::an_unanswered_log_write_is_never_an_acknowledgement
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
// formal: blocked — Match and replace the same head in the caller's session. | MongoDB driver | The caller requires the one matched head. | agent_log_audit_unit::an_unanswered_log_write_is_never_an_acknowledgement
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
// formal: core — Keep the Agent identity, incarnation and revisions in the original BSON fields. | BSON | Encode the matching filter and no-op update. | agent_log_storage::write_plan::prepared_agent
pub fn prepared_active_agent_write(
    agent_id: &str,
    agent_revision: i64,
    incarnation: &str,
    head_revision: i64,
) -> (Document, Document) {
    let plan = write_plan::prepared_agent(agent_id, incarnation, agent_revision, head_revision);
    let (identity, id) = plan.identity;
    let (incarnation_field, incarnation) = plan.incarnation;
    let (agent_field, agent) = plan.agent_revision;
    let (head_field, head) = plan.head_revision;
    (
        doc! { identity: id, agent_field: agent, incarnation_field: incarnation, head_field: head },
        doc! { (plan.update): { head_field: head } },
    )
}

fn encode_gate_fence(plan: &write_plan::GateFence<'_>) -> Document {
    let (identity, id) = plan.identity;
    let (format_field, format) = plan.format;
    let (revision_field, revision) = plan.revision;
    let (admission_field, admission) = plan.admission;
    doc! { identity: id, format_field: format, revision_field: revision, admission_field: admission }
}

/// Record admission against the exact enabled gate observed by the caller.
// formal: core — Advance the persisted fence in the caller's transaction. | MongoDB driver | Use the enabled filter and exact increment. | agent_log_storage::write_plan::gate_increment
pub async fn fence_agent_log_gate(
    database: &Database,
    gate: &str,
    revision: i64,
    admission_fence: i64,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    let plan = write_plan::gate_increment(gate, revision, admission_fence);
    let mut filter = encode_gate_fence(&plan.fence);
    let (policy, enabled) = plan.policy;
    filter.insert(policy, enabled);
    database
        .collection::<Document>(plan.fence.collection)
        .update_one(
            filter,
            doc! { (plan.update): { (plan.fence.admission.0): plan.delta } },
        )
        .session(session)
        .await
}

/// Replace a gate only at its observed policy revision and admission fence.
// formal: core — Apply the original operator CAS in the caller's transaction. | MongoDB driver | Use the observed identity, format, revision and admission fence. | agent_log_storage::write_plan::gate_replacement
pub async fn replace_agent_log_gate(
    database: &Database,
    gate: &str,
    revision: i64,
    admission_fence: i64,
    row: Document,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    let plan = write_plan::gate_replacement(gate, revision, admission_fence);
    database
        .collection::<Document>(plan.collection)
        .replace_one(encode_gate_fence(&plan), row)
        .session(session)
        .await
}

/// Insert the first policy so a competing creator encounters the original unique key.
// formal: blocked — Insert the complete initial gate document in the supplied session. | MongoDB driver | The server's unique key refuses a second creator. | agent_log_audit_unit::an_unanswered_log_write_is_never_an_acknowledgement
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

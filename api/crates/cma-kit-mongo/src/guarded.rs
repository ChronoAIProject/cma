//! Session-bound writes for lifecycle documents and their asynchronous metadata.

use bson::{doc, Bson, Document};
use mongodb::{ClientSession, Collection};

#[path = "guarded_rules.rs"]
pub(crate) mod rules;
#[path = "guarded_types.rs"]
mod types;
pub use types::{
    FenceCheck, GuardedWriteError, LifecycleSchema, NestedGeneration, PreemptionOutcome,
    TransitionOutcome,
};

/// A takeover that its caller sends in a batch of its own.
#[derive(Debug)]
pub struct PlannedPreemption {
    /// The fence that the row has after the takeover.
    pub fence: u64,
    pub filter: Document,
    pub update: Document,
}

const LEASE: &str = "op_lease";
const FENCE: &str = "op_fence";
const FENCE_PATH: &str = "op_lease.op_fence";
const FENCE_EXPRESSION: &str = "$op_lease.op_fence";
const STATUS: &str = "status";
const REVISION: &str = "revision";

// formal: core — Encode the caller's terminal statuses as the MongoDB exclusion predicate. | BSON boundary | BSON Document boundary | guarded::rules::guarded_terminal_statuses
fn nonterminal(schema: &LifecycleSchema) -> Document {
    let statuses = rules::guarded_terminal_statuses(schema);
    doc! { STATUS: { "$nin": statuses } }
}

// formal: core — Visit BSON update operators and their fields in document order. Refuse a malformed operator before visiting fields and protect both ends of a rename. | BSON boundary | bson::Document iteration and Bson variant projection | guarded::rules::guarded_update_operator
fn validate_mutation(mutation: &Document, protected: &[&str]) -> Result<(), GuardedWriteError> {
    use rules::GuardedUpdateOperator;

    for (operator, fields) in mutation {
        let fields = fields.as_document();
        let operator = rules::guarded_update_operator(operator.as_bytes(), fields.is_some());
        match operator {
            GuardedUpdateOperator::InvalidDocument => {
                return Err(GuardedWriteError::Invalid(
                    "expected an update document".into(),
                ));
            }
            GuardedUpdateOperator::InvalidOperator => {
                return Err(GuardedWriteError::Invalid(
                    "expected an update operator".into(),
                ));
            }
            GuardedUpdateOperator::Rename | GuardedUpdateOperator::Update => {}
        }
        for (path, value) in fields.expect("classified update document") {
            let destination = value.as_str().map(str::as_bytes);
            if protected.iter().any(|field| {
                rules::guarded_update_touches(
                    operator,
                    path.as_bytes(),
                    destination,
                    field.as_bytes(),
                )
            }) {
                return Err(GuardedWriteError::Invalid(
                    "guarded mutation touches a protected lifecycle field".into(),
                ));
            }
        }
    }
    Ok(())
}

/// The fence of a row, or none for a row that no operation has taken.
// formal: core — Treat absent or null leases as vacant and preserve a stored BSON lease document. | BSON boundary | bson::Document::get and Bson variants supply the observation before the fence decoder runs. | guarded::rules::guarded_lease_record
pub fn stored_fence(document: &Document) -> Result<Option<i64>, GuardedWriteError> {
    use rules::ObservedLease;

    let observed = match document.get(LEASE) {
        None | Some(Bson::Null) => ObservedLease::Vacant,
        Some(Bson::Document(lease)) => ObservedLease::Envelope(lease),
        _ => ObservedLease::Malformed,
    };
    rules::guarded_lease_record(observed)
        .map_err(|message| GuardedWriteError::Invalid(message.into()))?
        .map(lease_fence)
        .transpose()
}

// formal: core — Accept only nonnegative BSON integers and preserve the field-specific diagnostic. | BSON boundary | bson::Document::get and Bson variants project supported integer widths. | guarded::rules::guarded_lease_integer
fn lease_fence(lease: &Document) -> Result<i64, GuardedWriteError> {
    let observed = match lease.get(FENCE) {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        _ => None,
    };
    rules::guarded_lease_integer(observed)
        .map_err(|message| GuardedWriteError::Invalid(message.into()))
}

// formal: core — Read the exact lifecycle record and its proved field projection. | MongoDB boundary | BSON encodes the filter and MongoDB supplies the row or driver error in the original session. | guarded::rules::guarded_lifecycle_read
async fn read_lifecycle(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
) -> Result<Option<Document>, GuardedWriteError> {
    let read = rules::guarded_lifecycle_read(id);
    let [(id_field, id_projection), (lease_field, lease_projection), (status_field, status_projection)] =
        read.projection;
    let filter = doc! { id_field: read.id };
    let projection = doc! {
        id_field: id_projection,
        lease_field: lease_projection,
        status_field: status_projection,
    };
    coll.find_one(filter)
        .projection(projection)
        .comment(Bson::from(read.comment))
        .session(session)
        .await
        .map_err(GuardedWriteError::from)
}

// formal: core — Return the observed fence, including absence, after decoding the original MongoDB row. | driver boundary | The same session supplies the stored lease. | guarded::rules::guarded_lease_record
async fn read_stored_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
) -> Result<Option<i64>, GuardedWriteError> {
    match read_lifecycle(coll, session, id).await? {
        Some(document) => stored_fence(&document),
        None => Ok(None),
    }
}

/// Verify the fence before consulting an operation receipt in the same transaction.
///
/// `Current` also permits replay after the status has advanced. A fresh write
/// must still pass the atomic status and fence predicates of [`transition_with_fence`].
// formal: core — Validate the requested integer range before reading the fence. | driver boundary | Keep the original MongoDB session and apply the readback rule. | guarded::rules::guarded_fence_read
pub async fn check_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
) -> Result<FenceCheck, GuardedWriteError> {
    let expected = crate::signed(expected_fence, FENCE).map_err(GuardedWriteError::Invalid)?;
    let stored = read_stored_fence(coll, session, id).await?;
    Ok(rules::guarded_fence_read(stored, Some(expected)))
}

/// Apply an operator update to the in-flight lifecycle state held by this fence.
/// Keep the lease fence on completion so a subsequent claim can advance it.
// formal: core — Await the guarded transition with the original arguments and an empty additional predicate. | guarded::rules::guarded_write_matched
pub async fn transition_with_fence(
    schema: &LifecycleSchema,
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
    expected_status: &str,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    transition_with_fence_where(
        schema,
        coll,
        session,
        id,
        expected_fence,
        expected_status,
        Document::new(),
        mutation,
    )
    .await
}

/// Conjoin an additional admission predicate with the mandatory lifecycle guards.
/// A false predicate on a current fence returns [`TransitionOutcome::Superseded`].
#[allow(clippy::too_many_arguments)]
// formal: core — Submit the guarded transition and reread the fence only on a write miss. | driver boundary | Use the driver match count and original fence readback. | guarded::rules::guarded_write_matched
pub async fn transition_with_fence_where(
    schema: &LifecycleSchema,
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
    expected_status: &str,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let expected = crate::signed(expected_fence, FENCE).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(&mutation, &[FENCE_PATH])?;
    let result = coll
        .update_one(
            lifecycle_filter(schema, id, Some(expected), expected_status, predicate),
            mutation,
        )
        .comment(Bson::from("lifecycle.transition"))
        .session(&mut *session)
        .await?;
    if rules::guarded_write_matched(result.matched_count) {
        return Ok(TransitionOutcome::Applied);
    }
    // Classify ordering before status so an old receipt cannot mask a stale worker.
    let stored = read_stored_fence(coll, session, id).await?;
    let fence = rules::guarded_fence_read(stored, Some(expected));
    Ok(rules::guarded_transition_miss(fence))
}

/// Guard a steady-state admission in the caller's aggregate write.
/// Pass `None` only when the predecessor lease is absent or null.
/// The caller supplies the revision and other admission predicates, installs
/// the successor lease, and settles the command in the same session.
// formal: core — Validate the requested fence range before BSON filter assembly. | BSON boundary | BSON Document and driver predicates | guarded::rules::guarded_lease_filter
pub fn lifecycle_admission_filter(
    schema: &LifecycleSchema,
    id: &str,
    expected_fence: Option<u64>,
    expected_status: &str,
    predicate: Document,
) -> Result<Document, GuardedWriteError> {
    let expected = expected_fence
        .map(|fence| crate::signed(fence, FENCE))
        .transpose()
        .map_err(GuardedWriteError::Invalid)?;
    Ok(lifecycle_filter(
        schema,
        id,
        expected,
        expected_status,
        predicate,
    ))
}

// formal: core — Encode exact status, nonterminal state, optional caller filter, and the selected lease predicate. | BSON boundary | bson::doc and MongoDB aggregation expressions | guarded::rules::guarded_lease_filter
fn lifecycle_filter(
    schema: &LifecycleSchema,
    id: &str,
    expected_fence: Option<i64>,
    expected_status: &str,
    predicate: Document,
) -> Document {
    let mut conditions = vec![doc! { STATUS: expected_status }, nonterminal(schema)];
    let predicate_empty = predicate.is_empty();
    conditions.extend(rules::guarded_additional_predicate(
        predicate,
        predicate_empty,
    ));
    let mut filter = doc! { "_id": id, "$and": conditions };
    let lease_condition = match rules::guarded_lease_filter(expected_fence) {
        rules::GuardedLeaseFilter::Exact(expected) => {
            filter.insert(FENCE_PATH, expected);
            // Aggregation $type rejects arrays even when they contain integers.
            doc! { "$in": [{ "$type": FENCE_EXPRESSION }, ["int", "long"]] }
        }
        rules::GuardedLeaseFilter::Vacant => {
            doc! { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] }
        }
    };
    filter.insert(
        "$expr",
        doc! { "$and": [{ "$eq": [{ "$type": "$status" }, "string"] }, lease_condition] },
    );
    filter
}

/// Take over a document in any nonterminal status and return the new fence.
/// The supplied lease replaces the old lease; a resource with no prior lease
/// starts at fence one.
// formal: core — Preempt only after guarded mutation validation and the readback eligibility check. | driver boundary | MongoDB supplies the original row and BSON provides the stored status. | guarded::rules::guarded_preemption_read
pub async fn preempt_with_fence(
    schema: &LifecycleSchema,
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    new_lease: Document,
    mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    validate_mutation(&mutation, &[LEASE])?;
    let document = read_lifecycle(coll, session, id).await?;
    let observed = document
        .as_ref()
        .map(|document| (document, document.get_str(STATUS).ok()));
    let Some(document) = rules::guarded_preemption_read(schema, observed) else {
        return Ok(PreemptionOutcome::Superseded);
    };
    let current = stored_fence(document)?;
    let planned = planned_preemption(schema, id, current, new_lease, mutation)?;
    preempt_cas(coll, session, id, current, planned).await
}

/// Take over a nonterminal document whose fence was already read in this
/// snapshot transaction, running the same guarded compare-and-swap.
// formal: core — Validate the mutation and requested fence range before applying the preemption plan. | driver boundary | Forward the original snapshot session and lease through preempt_cas. | guarded::rules::guarded_preemption_write
pub async fn preempt_with_known_fence(
    schema: &LifecycleSchema,
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    current_fence: Option<u64>,
    new_lease: Document,
    mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    validate_mutation(&mutation, &[LEASE])?;
    let current = current_fence
        .map(|fence| crate::signed(fence, FENCE))
        .transpose()
        .map_err(GuardedWriteError::Invalid)?;
    let planned = planned_preemption(schema, id, current, new_lease, mutation)?;
    preempt_cas(coll, session, id, current, planned).await
}

/// Refuse a fence that no row can have, before a write is planned with it.
// formal: core — Accept only the nonnegative fences that the row decoder accepts. | guarded::rules::guarded_lease_integer
fn readable_fence(fence: i64) -> Result<i64, GuardedWriteError> {
    rules::guarded_lease_integer(Some(fence))
        .map_err(|message| GuardedWriteError::Invalid(message.into()))
}

/// Plan the takeover of a nonterminal document whose stored fence is `current`.
/// The write takes the row only while it still has that fence.
// formal: core — Protect the lease, take the next fence and exclude the caller's terminal statuses. | BSON boundary | Read the exact $set field presence. BSON encodes the filter and the update. | guarded::rules::guarded_preemption_write
pub fn planned_preemption(
    schema: &LifecycleSchema,
    id: &str,
    current: Option<i64>,
    mut new_lease: Document,
    mut mutation: Document,
) -> Result<PlannedPreemption, GuardedWriteError> {
    validate_mutation(&mutation, &[LEASE])?;
    let current = current.map(readable_fence).transpose()?;
    let plan = rules::guarded_preemption_write(current, mutation.contains_key("$set")).ok_or_else(
        || GuardedWriteError::Invalid("op_fence exceeds the BSON integer range".into()),
    )?;
    let fence = crate::unsigned(plan.next_fence, FENCE).map_err(GuardedWriteError::Invalid)?;
    new_lease.insert(FENCE, plan.next_fence);
    if plan.create_set {
        mutation.insert("$set", Document::new());
    }
    mutation
        .get_document_mut("$set")
        .expect("validated update operator")
        .insert(LEASE, new_lease);
    let mut filter = doc! { "_id": id, FENCE_PATH: current };
    filter.extend(nonterminal(schema));
    Ok(PlannedPreemption {
        fence,
        filter,
        update: mutation,
    })
}

// formal: core — Apply the lease advance, then reread only after a compare-and-swap miss. | driver boundary | MongoDB supplies the match count and the fence at readback. | guarded::rules::guarded_write_matched
async fn preempt_cas(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    current: Option<i64>,
    planned: PlannedPreemption,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    let result = coll
        .update_one(planned.filter, planned.update)
        .comment(Bson::from("lifecycle.preempt"))
        .session(&mut *session)
        .await?;
    if rules::guarded_write_matched(result.matched_count) {
        return Ok(PreemptionOutcome::Applied {
            fence: planned.fence,
        });
    }
    let stored = read_stored_fence(coll, session, id).await?;
    let fence = rules::guarded_fence_read(stored, current);
    Ok(rules::guarded_preemption_miss(fence))
}

/// Apply an asynchronous side write under the runtime generation that produced it.
// formal: core — Validate the caller's top-level generation and its protected fields, then apply the match-count rule. | driver boundary | MongoDB applies the exact generation filter and original mutation. | guarded::rules::guarded_side_write_outcome
pub async fn side_write_with_generation(
    schema: &LifecycleSchema,
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_generation: u64,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let field = schema.generation;
    let generation =
        crate::signed(expected_generation, field).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(&mutation, &rules::guarded_generation_fields(schema))?;
    let mut filter = doc! { "_id": id, field: generation };
    filter.extend(nonterminal(schema));
    apply_side_write(coll, session, filter, mutation).await
}

/// Attach metadata to a terminal publication under its exact revision and
/// retained operation lease. A mismatched row supersedes the side write.
#[allow(clippy::too_many_arguments)]
// formal: core — Require one of the caller's terminal statuses before lease, revision and mutation validation. | driver boundary | MongoDB matches every supplied guard atomically and supplies the resulting match count. | guarded::rules::guarded_terminal
pub async fn side_write_on_terminal(
    schema: &LifecycleSchema,
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_status: &str,
    expected_revision: u64,
    expected_lease: &Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    if !rules::guarded_terminal(schema, expected_status) {
        return Err(GuardedWriteError::Invalid(
            "expected a terminal status".into(),
        ));
    }
    let fence = lease_fence(expected_lease)?;
    let revision =
        crate::signed(expected_revision, REVISION).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(
        &mutation,
        &[
            STATUS,
            REVISION,
            LEASE,
            "record.status",
            "record.revision",
            "record.op_lease",
        ],
    )?;
    let filter = doc! {
        "_id": id,
        FENCE_PATH: fence,
        "$expr": { "$and": [
            { "$eq": ["$status", { "$literal": expected_status }] },
            { "$in": [{ "$type": "$revision" }, ["int", "long"]] },
            { "$eq": ["$revision", revision] },
            { "$in": [{ "$type": FENCE_EXPRESSION }, ["int", "long"]] },
            { "$eq": ["$op_lease", { "$literal": expected_lease }] },
        ] },
    };
    apply_side_write(coll, session, filter, mutation).await
}

/// Apply a metadata write under one of the caller's two nested generations.
/// The caller's owner, lineage, revision, and claim predicates are evaluated
/// in the same update as the generation and nonterminal status.
#[allow(clippy::too_many_arguments)]
// formal: core — Submit the proved generation filter with the unchanged mutation. | driver boundary | MongoDB supplies the match count to the side-write result rule. | guarded::rules::guarded_side_write_outcome
pub async fn side_write_with_generation_where(
    schema: &LifecycleSchema,
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    field: NestedGeneration,
    expected_generation: u64,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let filter =
        side_write_generation_filter(schema, id, field, expected_generation, predicate, &mutation)?;
    apply_side_write(coll, session, filter, mutation).await
}

/// Build the same metadata guard for an update owned by a transaction wrapper.
/// Submit the unchanged mutation with this filter in that transaction. A
/// zero-match update supersedes the result and its companion writes.
// formal: core — Compare the selected generation, protect the lifecycle paths with both nested generations and conjoin the supplied predicate. | BSON boundary | BSON Document and aggregation expressions | guarded::rules::guarded_generation_path
pub fn side_write_generation_filter(
    schema: &LifecycleSchema,
    id: &str,
    field: NestedGeneration,
    expected_generation: u64,
    predicate: Document,
    mutation: &Document,
) -> Result<Document, GuardedWriteError> {
    let path = rules::guarded_generation_path(schema, field);
    let generation =
        crate::signed(expected_generation, path).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(mutation, &rules::guarded_nested_fields(schema))?;
    let mut conditions = vec![nonterminal(schema)];
    let predicate_empty = predicate.is_empty();
    conditions.extend(rules::guarded_additional_predicate(
        predicate,
        predicate_empty,
    ));
    let generation_expr = format!("${path}");
    Ok(doc! {
        "_id": id,
        path: generation,
        "$and": conditions,
        "$expr": { "$and": [
            { "$eq": [{ "$type": "$status" }, "string"] },
            { "$in": [{ "$type": generation_expr }, ["int", "long"]] },
        ] },
    })
}

// formal: core — Map the acknowledged match count to the side-write outcome. | driver boundary | MongoDB supplies the count or the original driver error. | guarded::rules::guarded_side_write_outcome
async fn apply_side_write(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    filter: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let result = coll
        .update_one(filter, mutation)
        .comment(Bson::from("lifecycle.side_write"))
        .session(session)
        .await?;
    Ok(rules::guarded_side_write_outcome(result.matched_count))
}

#[cfg(test)]
#[path = "guarded_tests.rs"]
mod tests;

//! Session-bound writes for lifecycle documents and their asynchronous metadata.

use bson::{doc, Bson, Document};
use mongodb::{ClientSession, Collection};

#[path = "guarded_rules.rs"]
pub(crate) mod rules;
#[path = "guarded_types.rs"]
mod types;
pub use types::{
    FenceCheck, GuardedWriteError, PreemptionOutcome, RuntimeGenerationField, TransitionOutcome,
};

const LEASE: &str = "op_lease";
const FENCE: &str = "op_fence";
const FENCE_PATH: &str = "op_lease.op_fence";
const FENCE_EXPRESSION: &str = "$op_lease.op_fence";
const GENERATION: &str = "runtime_generation";
const STATUS: &str = "status";
const REVISION: &str = "revision";

// formal: core — Encode the three terminal statuses as the MongoDB exclusion predicate. | BSON boundary | BSON Document boundary | guarded::rules::guarded_terminal_statuses
fn nonterminal() -> Document {
    let statuses = rules::guarded_terminal_statuses();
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

// formal: core — Treat absent or null leases as vacant and preserve a stored BSON lease document. | BSON boundary | bson::Document::get and Bson variants supply the observation before the fence decoder runs. | guarded::rules::guarded_lease_record
fn stored_fence(document: &Document) -> Result<Option<i64>, GuardedWriteError> {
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

// formal: blocked — Issue one lifecycle lookup in the caller's session with the original projection. | driver boundary | MongoDB Collection::find_one, ClientSession and await. | guarded_boundary::guarded_refusals_precede_mongo_access
async fn read_lifecycle(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
) -> Result<Option<Document>, GuardedWriteError> {
    Ok(coll
        .find_one(doc! { "_id": id })
        .projection(doc! { "_id": 0, LEASE: 1, STATUS: 1 })
        .comment(Bson::from("lifecycle.read_fence"))
        .session(session)
        .await?)
}

// formal: blocked — Map the exact observed fence through guarded_fence_read and preserve driver and decode errors. | driver boundary | MongoDB Collection::find_one and ClientSession are carried by the async coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_refusals_precede_mongo_access
async fn read_fence_check(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected: Option<i64>,
) -> Result<FenceCheck, GuardedWriteError> {
    let document = read_lifecycle(coll, session, id).await?;
    let stored = match document {
        Some(document) => stored_fence(&document)?,
        None => None,
    };
    Ok(rules::guarded_fence_read(stored, expected))
}

/// Verify the fence before consulting an operation receipt in the same transaction.
///
/// `Current` also permits replay after the status has advanced. A fresh write
/// must still pass the atomic status and fence predicates of [`transition_with_fence`].
// formal: blocked — Range-check the request with signed_value before reading the persisted fence and applying guarded_fence_read. | driver boundary | MongoDB ClientSession crosses the async fence-read coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_refusals_precede_mongo_access
pub async fn check_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
) -> Result<FenceCheck, GuardedWriteError> {
    let expected = crate::signed(expected_fence, FENCE).map_err(GuardedWriteError::Invalid)?;
    read_fence_check(coll, session, id, Some(expected)).await
}

/// Apply an operator update to the in-flight lifecycle state held by this fence.
/// Keep the lease fence on completion so a subsequent claim can advance it.
// formal: blocked — Forward the unmodified transition with no additional predicate to the guarded update. | driver boundary | BSON Document, MongoDB ClientSession and the delegated async write coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
pub async fn transition_with_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
    expected_status: &str,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    transition_with_fence_where(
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
// formal: blocked — Apply guarded_write_matched first and guarded_transition_miss only after reading a missed fence. | driver boundary | MongoDB UpdateResult, ClientSession and the async update/read coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
pub async fn transition_with_fence_where(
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
            lifecycle_filter(id, Some(expected), expected_status, predicate),
            mutation,
        )
        .comment(Bson::from("lifecycle.transition"))
        .session(&mut *session)
        .await?;
    if rules::guarded_write_matched(result.matched_count) {
        return Ok(TransitionOutcome::Applied);
    }
    // Classify ordering before status so an old receipt cannot mask a stale worker.
    let fence = read_fence_check(coll, session, id, Some(expected)).await?;
    Ok(rules::guarded_transition_miss(fence))
}

/// Guard a steady-state admission in the caller's aggregate write.
/// Pass `None` only when the predecessor lease is absent or null.
/// The caller supplies the revision and other admission predicates, installs
/// the successor lease, and settles the command in the same session.
// formal: core — Validate the requested fence range before BSON filter assembly. | BSON boundary | BSON Document and driver predicates | guarded::rules::guarded_lease_filter
pub fn lifecycle_admission_filter(
    id: &str,
    expected_fence: Option<u64>,
    expected_status: &str,
    predicate: Document,
) -> Result<Document, GuardedWriteError> {
    let expected = expected_fence
        .map(|fence| crate::signed(fence, FENCE))
        .transpose()
        .map_err(GuardedWriteError::Invalid)?;
    Ok(lifecycle_filter(id, expected, expected_status, predicate))
}

// formal: core — Encode exact status, nonterminal state, optional caller filter, and the selected lease predicate. | BSON boundary | bson::doc and MongoDB aggregation expressions | guarded::rules::guarded_lease_filter
fn lifecycle_filter(
    id: &str,
    expected_fence: Option<i64>,
    expected_status: &str,
    predicate: Document,
) -> Document {
    let mut conditions = vec![doc! { STATUS: expected_status }, nonterminal()];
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
// formal: blocked — Use guarded_preemption_read before decoding the existing fence, then apply guarded_preemption_write. | driver boundary | MongoDB find_one, BSON Document and the async read/write coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
pub async fn preempt_with_fence(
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
    let Some(document) = rules::guarded_preemption_read(observed) else {
        return Ok(PreemptionOutcome::Superseded);
    };
    let current = stored_fence(document)?;
    preempt_cas(coll, session, id, current, new_lease, mutation).await
}

/// Take over a nonterminal document whose fence was already read in this
/// snapshot transaction, running the same guarded compare-and-swap.
// formal: blocked — Validate the mutation before converting the known fence and applying guarded_preemption_write. | driver boundary | BSON Document, MongoDB ClientSession and the async preemption coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
pub async fn preempt_with_known_fence(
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
    preempt_cas(coll, session, id, current, new_lease, mutation).await
}

// formal: blocked — Use guarded_preemption_write, guarded_write_matched and guarded_preemption_miss in update/read order. | driver boundary | MongoDB UpdateResult, ClientSession and the async preemption coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
async fn preempt_cas(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    current: Option<i64>,
    mut new_lease: Document,
    mut mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    let plan = rules::guarded_preemption_write(current, mutation.contains_key("$set")).ok_or_else(
        || GuardedWriteError::Invalid("op_fence exceeds the BSON integer range".into()),
    )?;
    new_lease.insert(FENCE, plan.next_fence);
    if plan.create_set {
        mutation.insert("$set", Document::new());
    }
    mutation
        .get_document_mut("$set")
        .expect("validated update operator")
        .insert(LEASE, new_lease);
    let mut filter = doc! { "_id": id, FENCE_PATH: current };
    filter.extend(nonterminal());
    let result = coll
        .update_one(filter, mutation)
        .comment(Bson::from("lifecycle.preempt"))
        .session(&mut *session)
        .await?;
    if rules::guarded_write_matched(result.matched_count) {
        let fence = crate::unsigned(plan.next_fence, FENCE).map_err(GuardedWriteError::Invalid)?;
        return Ok(PreemptionOutcome::Applied { fence });
    }
    let fence = read_fence_check(coll, session, id, current).await?;
    Ok(rules::guarded_preemption_miss(fence))
}

/// Apply an asynchronous side write under the runtime generation that produced it.
// formal: blocked — Validate the generation and protected fields, then interpret the update with guarded_side_write_outcome. | driver boundary | BSON Document and the MongoDB update future are carried by the async coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
pub async fn side_write_with_generation(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_generation: u64,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let generation =
        crate::signed(expected_generation, GENERATION).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(&mutation, &[LEASE, STATUS, GENERATION])?;
    let mut filter = doc! { "_id": id, GENERATION: generation };
    filter.extend(nonterminal());
    apply_side_write(coll, session, filter, mutation).await
}

/// Attach metadata to a terminal publication under its exact revision and
/// retained operation lease. A mismatched row supersedes the side write.
// formal: blocked — Apply guarded_terminal before lease, revision and mutation validation, then use guarded_side_write_outcome. | driver boundary | BSON Document and the MongoDB update future are carried by the async coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_refusals_precede_mongo_access
pub async fn side_write_on_terminal(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_status: &str,
    expected_revision: u64,
    expected_lease: &Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    if !rules::guarded_terminal(expected_status) {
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

/// Apply a metadata write for a persisted Agent or Sandbox generation.
/// The caller's owner, lineage, revision, and claim predicates are evaluated
/// in the same update as the generation and nonterminal status.
// formal: blocked — Submit the guard and original mutation, then interpret the match with guarded_side_write_outcome. | driver boundary | BSON Document and MongoDB ClientSession cross the async update coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
pub async fn side_write_with_generation_where(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    field: RuntimeGenerationField,
    expected_generation: u64,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let filter =
        side_write_generation_filter(id, field, expected_generation, predicate, &mutation)?;
    apply_side_write(coll, session, filter, mutation).await
}

/// Build the same metadata guard for an update owned by a transaction wrapper.
/// Submit the unchanged mutation with this filter in that transaction. A
/// zero-match update supersedes the result and its companion writes.
// formal: core — Select the generation field, protect the lifecycle paths and conjoin the supplied predicate. | BSON boundary | BSON Document and aggregation expressions | guarded::rules::guarded_generation_path
pub fn side_write_generation_filter(
    id: &str,
    field: RuntimeGenerationField,
    expected_generation: u64,
    predicate: Document,
    mutation: &Document,
) -> Result<Document, GuardedWriteError> {
    let path = rules::guarded_generation_path(field);
    let generation =
        crate::signed(expected_generation, path).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(
        mutation,
        &[
            LEASE,
            STATUS,
            GENERATION,
            "record.op_lease",
            "record.status",
            rules::guarded_generation_path(RuntimeGenerationField::AgentConversation),
            rules::guarded_generation_path(RuntimeGenerationField::SandboxProvision),
        ],
    )?;
    let mut conditions = vec![nonterminal()];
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

// formal: blocked — Apply guarded_side_write_outcome to the original match count after preserving the driver error. | driver boundary | MongoDB UpdateResult and ClientSession cross the async update coroutine. Verus does not verify the driver types or the coroutine effects. | guarded_boundary::guarded_filters_preserve_exact_predicates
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

/// Build a lifecycle transition future with mandatory fence and status predicates.
#[macro_export]
macro_rules! guarded_update {
    ($coll:expr, $session:expr, $id:expr, $fence:expr, $status:expr, $mutation:expr $(,)?) => {
        $crate::guarded::transition_with_fence($coll, $session, $id, $fence, $status, $mutation)
    };
}

#[cfg(test)]
#[path = "guarded_tests.rs"]
mod tests;

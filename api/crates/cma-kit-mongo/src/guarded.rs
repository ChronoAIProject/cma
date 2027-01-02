//! Session-bound writes for lifecycle documents and their asynchronous metadata.

use bson::{doc, Bson, Document};
use mongodb::{ClientSession, Collection};

use crate::guarded_write_rules::{
    lifecycle_preemption, lifecycle_write_fence, lifecycle_write_filter, LifecycleFenceRead,
    LifecycleLeasePredicate, LifecyclePreemption,
};

pub mod rules;
#[path = "guarded_types.rs"]
mod types;
pub use rules::FenceCheck;
use rules::{
    additional_lifecycle_predicate, fence_diagnostic, lease_of, mutation_diagnostic, mutation_path,
    preemption_row, readable_fence, retired_status, retirement_condition, unmatched_write,
    update_fields, update_matched, FenceCell, FenceRefusal, LeaseCell, MutationRefusal,
    StoredLease, UnmatchedWrite,
};
pub use types::{GuardedWriteError, PreemptionOutcome, RuntimeGenerationField, TransitionOutcome};
pub use unknown_commit::{
    read_after_unknown_commit, start_unknown_commit_causal_session, start_unknown_commit_snapshot,
    start_unknown_commit_transaction,
};
mod unknown_commit;
pub mod unknown_commit_rules;

const LEASE: &str = "op_lease";
const FENCE: &str = "op_fence";
const FENCE_PATH: &str = "op_lease.op_fence";
const FENCE_EXPRESSION: &str = "$op_lease.op_fence";
const GENERATION: &str = "runtime_generation";
const STATUS: &str = "status";
const REVISION: &str = "revision";

fn nonterminal() -> Document {
    let (status, terminal) = retirement_condition(None).closed;
    doc! { status: { "$nin": terminal } }
}

fn invalid_mutation(refusal: MutationRefusal) -> GuardedWriteError {
    GuardedWriteError::Invalid(mutation_diagnostic(refusal).into())
}

// formal: no decision — Traverse BSON operators and fields in document order and apply cma_kit_mongo::guarded::rules::update_fields and cma_kit_mongo::guarded::rules::mutation_path. Case guarded::tests::mutation_reports_the_first_refusal_in_document_order
fn validate_mutation(mutation: &Document, protected: &[&str]) -> Result<(), GuardedWriteError> {
    for (operator, value) in mutation {
        let fields = update_fields(operator, value.as_document()).map_err(invalid_mutation)?;
        for (path, value) in fields {
            for field in protected {
                mutation_path(operator, path, value.as_str(), field).map_err(invalid_mutation)?;
            }
        }
    }
    Ok(())
}

// formal: no decision — Read the original BSON variants and apply cma_kit_mongo::guarded::rules::lease_of. Case guarded::tests::stored_fences_use_nonnegative_bson_integers
pub fn decode_stored_lease(lease: Option<&Bson>) -> StoredLease {
    let field = match lease {
        None => LeaseCell::Missing,
        Some(Bson::Null) => LeaseCell::Null,
        Some(Bson::Document(lease)) => LeaseCell::Record(observe_fence_field(lease)),
        Some(_) => LeaseCell::Other,
    };
    lease_of(field)
}

fn observe_fence_field(lease: &Document) -> FenceCell {
    match lease.get(FENCE) {
        None => FenceCell::Missing,
        Some(Bson::Null) => FenceCell::Null,
        Some(Bson::Int32(value)) => FenceCell::Int32(*value),
        Some(Bson::Int64(value)) => FenceCell::Int64(*value),
        Some(_) => FenceCell::Other,
    }
}

fn invalid_fence(stored: StoredLease, refusal: FenceRefusal) -> GuardedWriteError {
    GuardedWriteError::Invalid(fence_diagnostic(stored, refusal).into())
}

// formal: no decision — Decode the actual BSON lease and use cma_kit_mongo::guarded::rules::readable_fence. Case guarded::tests::stored_fence_keeps_the_exact_decode_diagnostics
fn stored_fence(document: &Document) -> Result<Option<i64>, GuardedWriteError> {
    let stored = decode_stored_lease(document.get(LEASE));
    readable_fence(stored).map_err(|refusal| invalid_fence(stored, refusal))
}

fn lease_fence(lease: &Document) -> Result<i64, GuardedWriteError> {
    let stored = lease_of(LeaseCell::Record(observe_fence_field(lease)));
    readable_fence(stored)
        .map(|fence| fence.expect("a decoded lease document is present"))
        .map_err(|refusal| invalid_fence(stored, refusal))
}

// formal: blocked — Await one projected lifecycle row. | MongoDB session | Preserve the caller's active transaction and original driver error. | guarded::mongo_tests::mongo_transition_checks_fence_before_status_and_receipt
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

// formal: blocked — Read the held fence once in the same session. | MongoDB session | Propagate the exact query and BSON refusals and apply cma_kit_mongo::guarded_write_rules::lifecycle_write_fence. | guarded::mongo_tests::mongo_transition_checks_fence_before_status_and_receipt
async fn read_fence_check(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected: Option<i64>,
) -> Result<FenceCheck, GuardedWriteError> {
    let row = read_lifecycle(coll, session, id).await?;
    let observed = row.as_ref().map(stored_fence).transpose()?;
    Ok(match lifecycle_write_fence(observed, expected) {
        LifecycleFenceRead::Current => FenceCheck::Current,
        LifecycleFenceRead::Superseded => FenceCheck::Superseded,
        LifecycleFenceRead::Stale => FenceCheck::StaleFence,
    })
}

/// Verify the fence before consulting an operation receipt in the same transaction.
///
/// `Current` also permits replay after the status has advanced. A fresh write
/// must still pass the atomic status and fence predicates of [`transition_with_fence`].
// formal: blocked — Check the exact stored signed fence under the caller's session. | MongoDB session | Pass the converted expected fence and the original effect result through unchanged. | guarded::mongo_tests::mongo_transition_checks_fence_before_status_and_receipt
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
// formal: blocked — Submit the guarded update and read again only when it matched no row. | MongoDB session | Use cma_kit_mongo::guarded::rules::update_matched and cma_kit_mongo::guarded::rules::unmatched_write. | guarded::mongo_tests::mongo_transition_checks_fence_before_status_and_receipt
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
    if update_matched(result.matched_count) {
        return Ok(TransitionOutcome::Applied);
    }
    // Classify ordering before status so an old receipt cannot mask a stale worker.
    Ok(
        match unmatched_write(read_fence_check(coll, session, id, Some(expected)).await?) {
            UnmatchedWrite::StaleFence => TransitionOutcome::StaleFence,
            UnmatchedWrite::Superseded => TransitionOutcome::Superseded,
        },
    )
}

/// Guard a steady-state admission in the caller's aggregate write.
/// Pass `None` only when the predecessor lease is absent or null.
/// The caller supplies the revision and other admission predicates, installs
/// the successor lease, and settles the command in the same session.
// formal: no decision — Convert the caller's fence, then render cma_kit_mongo::guarded_write_rules::lifecycle_write_filter including the exact caller predicate. Case guarded::tests::lifecycle_filter_keeps_the_caller_conjunct_and_distinguishes_lease_shapes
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

fn lifecycle_filter(
    id: &str,
    expected_fence: Option<i64>,
    expected_status: &str,
    predicate: Document,
) -> Document {
    let empty = predicate.is_empty();
    let plan = lifecycle_write_filter(
        id,
        expected_status,
        retirement_condition(expected_fence).closed.1,
        expected_fence,
        additional_lifecycle_predicate(predicate, empty),
    );
    let mut conditions = vec![
        doc! { STATUS: plan.status },
        doc! { STATUS: {"$nin": plan.nonterminal} },
    ];
    conditions.extend(plan.additional);
    let mut filter = doc! { "_id": plan.id, "$and": conditions };
    let lease_condition = match plan.lease {
        LifecycleLeasePredicate::Exact {
            fence,
            scalar_types,
        } => {
            filter.insert(FENCE_PATH, fence);
            // Aggregation $type rejects arrays even when they contain integers.
            doc! { "$in": [{ "$type": FENCE_EXPRESSION }, scalar_types] }
        }
        LifecycleLeasePredicate::Vacant { envelope_types } => {
            doc! { "$in": [{ "$type": "$op_lease" }, envelope_types] }
        }
    };
    filter.insert(
        "$expr",
        doc! { "$and": [{ "$eq": [{ "$type": "$status" }, plan.status_type] }, lease_condition] },
    );
    filter
}

/// Take over a document in any nonterminal status and return the new fence.
/// The supplied lease replaces the old lease; a resource with no prior lease
/// starts at fence one.
// formal: blocked — Read before replacing the held lease in one session. | MongoDB session | cma_kit_mongo::guarded::rules::preemption_row receives the original status Result and skips only an absent or terminal row before decoding its fence. | guarded::mongo_tests::mongo_preemption_replaces_lease_and_rolls_back_with_the_transaction
pub async fn preempt_with_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    new_lease: Document,
    mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    validate_mutation(&mutation, &[LEASE])?;
    let row = read_lifecycle(coll, session, id).await?;
    let Some(document) = preemption_row(
        row.as_ref()
            .map(|document| (document, document.get_str(STATUS))),
    ) else {
        return Ok(PreemptionOutcome::Superseded);
    };
    let current = stored_fence(document)?;
    preempt_cas(coll, session, id, current, new_lease, mutation).await
}

/// Take over a nonterminal document whose fence was already read in this
/// snapshot transaction, running the same guarded compare-and-swap.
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

// formal: blocked — Update the retained lease at the fence that was read. | MongoDB session | Apply cma_kit_mongo::guarded_write_rules::lifecycle_preemption and cma_kit_mongo::guarded::rules::unmatched_write around the atomic write. | guarded::mongo_tests::mongo_preemption_cannot_replace_a_concurrently_advanced_fence
async fn preempt_cas(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    current: Option<i64>,
    new_lease: Document,
    mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    let stored = current.map_or(StoredLease::Absent, StoredLease::Fence);
    let plan = lifecycle_preemption(current, mutation.contains_key("$set"))
        .ok_or_else(|| invalid_fence(stored, FenceRefusal::Exhausted))?;
    let (filter, mutation) = preempt_documents(id, plan, new_lease, mutation);
    let result = coll
        .update_one(filter, mutation)
        .comment(Bson::from("lifecycle.preempt"))
        .session(&mut *session)
        .await?;
    if update_matched(result.matched_count) {
        let fence = crate::unsigned(plan.next, FENCE).map_err(GuardedWriteError::Invalid)?;
        return Ok(PreemptionOutcome::Applied { fence });
    }
    Ok(
        match unmatched_write(read_fence_check(coll, session, id, plan.current).await?) {
            UnmatchedWrite::StaleFence => PreemptionOutcome::StaleFence,
            UnmatchedWrite::Superseded => PreemptionOutcome::Superseded,
        },
    )
}

// formal: no decision — Encode the exact cma_kit_mongo::guarded::rules::retirement_condition and cma_kit_mongo::guarded_write_rules::lifecycle_preemption. Case guarded::tests::preempt_replacement_keeps_existing_update_fields
fn preempt_documents(
    id: &str,
    plan: LifecyclePreemption,
    mut new_lease: Document,
    mut mutation: Document,
) -> (Document, Document) {
    new_lease.insert(FENCE, plan.next);
    if plan.create_set {
        mutation.insert("$set", Document::new());
    }
    mutation
        .get_document_mut("$set")
        .expect("validated update operator")
        .insert(LEASE, new_lease);
    let condition = retirement_condition(plan.current);
    let (fence_path, current) = condition.fence;
    let (status, terminal) = condition.closed;
    let filter = doc! { "_id": id, fence_path: current, status: { "$nin": terminal } };
    (filter, mutation)
}

/// Apply an asynchronous side write under the runtime generation that produced it.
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
pub async fn side_write_on_terminal(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_status: &str,
    expected_revision: u64,
    expected_lease: &Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    if !retired_status(expected_status) {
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
pub fn side_write_generation_filter(
    id: &str,
    field: RuntimeGenerationField,
    expected_generation: u64,
    predicate: Document,
    mutation: &Document,
) -> Result<Document, GuardedWriteError> {
    let path = field.path();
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
            RuntimeGenerationField::AgentConversation.path(),
            RuntimeGenerationField::SandboxProvision.path(),
        ],
    )?;
    let mut conditions = vec![nonterminal()];
    if !predicate.is_empty() {
        conditions.push(predicate);
    }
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
    Ok(if update_matched(result.matched_count) {
        TransitionOutcome::Applied
    } else {
        TransitionOutcome::Superseded
    })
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

#[cfg(test)]
#[path = "guarded_mongo_tests.rs"]
mod mongo_tests;

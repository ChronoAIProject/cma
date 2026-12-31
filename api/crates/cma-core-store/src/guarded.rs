//! Guarded lifecycle writes of the stored Agents, Sandboxes and Workspaces.
//!
//! The field names and final statuses are fixed here. A caller names only the
//! record, its fence or generation, and its own additional predicate.

use cma_kit_mongo::guarded as kit;
pub use cma_kit_mongo::guarded::{
    check_fence, stored_fence, FenceCheck, GuardedWriteError, PlannedPreemption, PreemptionOutcome,
    TransitionOutcome,
};
use mongodb::{bson::Document, ClientSession, Collection};

#[path = "guarded_rules.rs"]
pub mod rules;
pub use rules::RuntimeGenerationField;
use rules::{lifecycle_schema, runtime_generation};

/// Apply an update to the lifecycle state held by this fence.
// formal: core — Forward the update unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub async fn transition_with_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
    expected_status: &str,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    kit::transition_with_fence(
        &lifecycle_schema(),
        coll,
        session,
        id,
        expected_fence,
        expected_status,
        mutation,
    )
    .await
}

/// Conjoin an additional admission predicate with the lifecycle guards.
// formal: core — Forward the predicate and update unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub async fn transition_with_fence_where(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
    expected_status: &str,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    kit::transition_with_fence_where(
        &lifecycle_schema(),
        coll,
        session,
        id,
        expected_fence,
        expected_status,
        predicate,
        mutation,
    )
    .await
}

/// Guard a steady-state admission in the caller's aggregate write.
// formal: core — Forward the admission predicate unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub fn lifecycle_admission_filter(
    id: &str,
    expected_fence: Option<u64>,
    expected_status: &str,
    predicate: Document,
) -> Result<Document, GuardedWriteError> {
    kit::lifecycle_admission_filter(
        &lifecycle_schema(),
        id,
        expected_fence,
        expected_status,
        predicate,
    )
}

/// Take over a document in any status that is not final and return the new fence.
// formal: core — Forward the lease and update unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub async fn preempt_with_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    new_lease: Document,
    mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    kit::preempt_with_fence(&lifecycle_schema(), coll, session, id, new_lease, mutation).await
}

/// Take over a document whose fence was already read in this transaction.
// formal: core — Forward the known fence, lease and update unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub async fn preempt_with_known_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    current_fence: Option<u64>,
    new_lease: Document,
    mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    kit::preempt_with_known_fence(
        &lifecycle_schema(),
        coll,
        session,
        id,
        current_fence,
        new_lease,
        mutation,
    )
    .await
}

/// Plan the takeover of a document whose fence was already read, for a batch of the caller.
// formal: core — Forward the stored fence, lease and update unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub fn planned_preemption(
    id: &str,
    current: Option<i64>,
    new_lease: Document,
    mutation: Document,
) -> Result<PlannedPreemption, GuardedWriteError> {
    kit::planned_preemption(&lifecycle_schema(), id, current, new_lease, mutation)
}

/// Apply a side write under the runtime generation that produced it.
// formal: core — Forward the generation and update unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub async fn side_write_with_generation(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_generation: u64,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    kit::side_write_with_generation(
        &lifecycle_schema(),
        coll,
        session,
        id,
        expected_generation,
        mutation,
    )
    .await
}

/// Attach metadata to a final record under its exact revision and retained lease.
// formal: core — Forward the status, revision, lease and update unchanged with the bound lifecycle fields. | guarded::rules::lifecycle_schema
pub async fn side_write_on_terminal(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_status: &str,
    expected_revision: u64,
    expected_lease: &Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    kit::side_write_on_terminal(
        &lifecycle_schema(),
        coll,
        session,
        id,
        expected_status,
        expected_revision,
        expected_lease,
        mutation,
    )
    .await
}

/// Apply a metadata write for a persisted Agent or Sandbox generation.
#[allow(clippy::too_many_arguments)]
// formal: core — Submit the update under the generation path of its owner. | guarded::rules::runtime_generation
pub async fn side_write_with_generation_where(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    field: RuntimeGenerationField,
    expected_generation: u64,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    kit::side_write_with_generation_where(
        &lifecycle_schema(),
        coll,
        session,
        id,
        runtime_generation(field),
        expected_generation,
        predicate,
        mutation,
    )
    .await
}

/// Build the same metadata guard for an update owned by a transaction wrapper.
// formal: core — Encode the generation path of its owner. | guarded::rules::runtime_generation
pub fn side_write_generation_filter(
    id: &str,
    field: RuntimeGenerationField,
    expected_generation: u64,
    predicate: Document,
    mutation: &Document,
) -> Result<Document, GuardedWriteError> {
    kit::side_write_generation_filter(
        &lifecycle_schema(),
        id,
        runtime_generation(field),
        expected_generation,
        predicate,
        mutation,
    )
}

/// Build a lifecycle transition future with mandatory fence and status predicates.
#[macro_export]
macro_rules! guarded_update {
    ($coll:expr, $session:expr, $id:expr, $fence:expr, $status:expr, $mutation:expr $(,)?) => {
        $crate::guarded::transition_with_fence($coll, $session, $id, $fence, $status, $mutation)
    };
}

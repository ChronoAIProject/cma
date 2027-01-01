//! Close an expired publication by proving its source and fencing its commit.
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_capacity_recovery::observations::{
        cohort,
        rules::{Outcome, Stage},
    },
    agent_log_segments::{
        incarnation, publication, read_format, transaction_scope::TransactionScope, PUBLICATIONS,
    },
    agent_worker_transaction::{
        adoption_witness::{
            expired, matches_source, unavailable, unresolved, State, Witness, FIELD,
        },
        skill_result::rules::stored_parent,
    },
    core_store::CoreStore,
    transaction_terminal::{publication::commit_transaction, GuardedTerminal as _},
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentWorkLease};
use mongodb::bson::{doc, Document};

pub mod rules;
use rules::{
    retained_source, retired_by, retired_position, retirement_due, retirement_written, unpublished,
    RetainedSource,
};

/// Retire the admitted witness of this row once its lease has ended.
// formal: core — Retire an expired witness in its own transaction, or abort it. | MongoDB driver, clock and metrics recorder | The driver commits or aborts, and a known retirement is counted once. Also decided by agent_worker_transaction::pending_adoption::retirement::rules::retirement_written, agent_worker_transaction::pending_adoption::retirement::rules::retired_by. | agent_worker_transaction::pending_adoption::retirement::rules::retirement_due
pub async fn retire_expired(
    store: &CoreStore,
    row: &Document,
    agent: &Agent,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    now: &str,
) -> Result<bool, SandboxStoreError> {
    let Some(witness) = Witness::read(row).map_err(|_| unavailable())? else {
        return Ok(false);
    };
    if !retirement_due(witness.state, expired(&witness, now), witness.lease_live()) {
        return Ok(false);
    }
    let agents = store.agents();
    let mut session = agents
        .client()
        .start_session()
        .await
        .map_err(|_| unavailable())?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(|_| unavailable())?;
    let result = retire(store, agent, &witness, read_agent, &mut scope).await;
    if !retirement_written(result.as_ref().ok().copied()) {
        scope
            .release()
            .abort_guarded()
            .await
            .map_err(|_| unavailable())?;
        return result.map_err(|_| unavailable());
    }
    let retired = retired_by(commit_transaction(scope.release()).await).ok_or_else(unavailable)?;
    if retired {
        cohort(Stage::Blocked, Outcome::KnownAbort);
    }
    Ok(retired)
}

// formal: core — Write the retired state only on the unchanged source without a receipt. | MongoDB driver, BSON and the row reader of the caller | The two reads and the write run in the transaction. Also decided by agent_worker_transaction::pending_adoption::retirement::rules::unpublished, agent_worker_transaction::pending_adoption::retirement::rules::retired_position, agent_access_requests::worker_rules::exactly_one_match. | agent_worker_transaction::pending_adoption::retirement::rules::retained_source
async fn retire(
    store: &CoreStore,
    agent: &Agent,
    witness: &Witness,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    scope: &mut TransactionScope<'_>,
) -> Result<bool, ApplyError> {
    let agents = store.agents();
    let row = scope
        .find_one(&agents, doc! {"_id": agent.id.as_str()})
        .await
        .map_err(ApplyError::Driver)?;
    let row = stored_parent(row).map_err(|_| unresolved())?;
    let current = read_agent(&row).map_err(ApplyError::Domain)?;
    let stored = Witness::read(&row)?;
    let format = read_format(&row).map(|format| format.is_some());
    let source = matches_source(witness, &current);
    match retained_source(
        stored.as_ref() == Some(witness),
        format.as_ref().ok().copied(),
        source.as_ref().ok().copied(),
    ) {
        RetainedSource::Unchanged => {}
        RetainedSource::Changed => return Ok(false),
        RetainedSource::FormatUnreadable => return format.map_err(ApplyError::Domain),
        RetainedSource::SourceUnreadable => return source,
    }
    let receipts = agents
        .client()
        .database(&agents.namespace().db)
        .collection::<Document>(PUBLICATIONS);
    let id = publication::identity(
        current.id.as_str(),
        &incarnation(&current),
        &witness.operation().key,
    );
    let receipt = scope
        .find_one(&receipts, doc! {"_id": id})
        .await
        .map_err(ApplyError::Driver)?;
    // Completion updates the witness and format in the same transaction.
    // A receipt with an admitted legacy witness cannot authorize replacement.
    if !unpublished(receipt) {
        return Err(unresolved());
    }
    let lease = current.work.lease.as_ref();
    let position = retired_position(
        current.revision,
        current.conversation.last_seq,
        lease.map(|lease| lease.fence),
    );
    let (Some(lease), Some(position)) = (lease, position) else {
        return Err(unresolved());
    };
    let filter = expired_source(&current, witness, lease, position)?;
    let mut retired = witness.clone();
    retired.state = State::Retired;
    let result = scope
        .update_one(&agents, filter, doc! {"$set": {FIELD: retired.document()?}})
        .await
        .map_err(ApplyError::Driver)?;
    Ok(exactly_one_match(result.matched_count))
}

// formal: blocked — Select the Agent with this witness, its three positions and its ended lease. | BSON document builder | Every compared field is required, and the server checks that the lease has ended. | adoption_retirement::an_expired_witness_is_retired_in_one_transaction
fn expired_source(
    current: &Agent,
    witness: &Witness,
    lease: &AgentWorkLease,
    (revision, sequence, fence): (i64, i64, i64),
) -> Result<Document, ApplyError> {
    Ok(doc! {
        "_id": current.id.as_str(), FIELD: witness.document()?,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision, "record.revision": revision,
        "last_seq": sequence, "record.conversation.last_seq": sequence,
        "work_lease_fence": fence, "work_lease_holder": &lease.holder,
        "work_lease_expires_at": &lease.expires_at,
        "$expr": {"$not": [witness.lease_server_expression()]},
    })
}

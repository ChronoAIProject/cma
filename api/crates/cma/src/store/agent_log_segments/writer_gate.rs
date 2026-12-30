//! Durable, independent rollout cohorts. Publication admission writes the same
//! gate document as closure, so a stale process cannot admit through an old read.
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use crate::store::agent_log_integrity::TransactionLogError;

pub(in crate::store) use cma_core_store::agent_log_storage::{
    publication_admission::{GateName, GateProof},
    rollout_policy::{GateRecord, Policy},
    AGENT_LOG_GATES as COLLECTION,
};
use cma_core_store::{
    agent_log_reader_rules::gate_successor_revision,
    agent_log_storage::rollout_policy::{
        fence_selected_gate, invalid, replace_gate_policy, GateWriteError,
    },
};
#[cfg(test)]
use mongodb::bson;
#[path = "writer_gate_slots.rs"]
pub(in crate::store) mod slots;
pub(in crate::store) async fn read(
    database: &Database,
    name: GateName,
    session: &mut ClientSession,
) -> Result<Option<GateRecord>, TransactionLogError> {
    crate::store::stale_turns::find_with_proof_budget(
        &database.collection::<Document>(COLLECTION),
        doc! {"_id":name.as_str()},
        session,
        false,
    )
    .await
    .map_err(TransactionLogError::Driver)?
    .map(|row| GateRecord::read(name, row))
    .transpose()
    .map_err(Into::into)
}

pub(in crate::store) async fn read_scoped(
    database: &Database,
    name: GateName,
    scope: &mut super::transaction_scope::TransactionScope<'_>,
) -> Result<Option<GateRecord>, TransactionLogError> {
    read(database, name, scope.session()).await
}

pub(in crate::store) async fn selects_pending_worker_scoped(
    database: &Database,
    agent: &Agent,
    scope: &mut super::transaction_scope::TransactionScope<'_>,
) -> Result<bool, TransactionLogError> {
    selects_pending_worker(database, agent, scope.session()).await
}

pub(in crate::store) async fn selects_pending_worker(
    database: &Database,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    let incarnation = super::incarnation(agent);
    for name in [GateName::CapacityRecovery, GateName::Segments] {
        let selected = read(database, name, session).await?.is_some_and(|gate| {
            gate.policy
                .selects(agent.id.as_str(), agent.owner.as_str(), &incarnation)
        });
        if !selected {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Absence is closed. A successfully selected gate must be write-fenced in the
/// transaction that inserts the exact immutable publication admission.
pub(in crate::store) async fn select_and_fence(
    database: &Database,
    name: GateName,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<GateProof>, TransactionLogError> {
    let Some(gate) = read(database, name, session).await? else {
        return Ok(None);
    };
    fence_selected_gate(database, name, &gate, agent, session)
        .await
        .map_err(gate_error)
}

/// Explicit operator CAS, never a process-startup rewrite of durable policy.
/// The caller commits this transaction with the normal unknown-outcome rules.
pub(in crate::store) async fn replace(
    database: &Database,
    name: GateName,
    expected_revision: i64,
    policy: Policy,
    session: &mut ClientSession,
) -> Result<GateRecord, TransactionLogError> {
    policy.validate_for(name)?;
    let revision = gate_successor_revision(expected_revision).ok_or(SandboxStoreError::Conflict)?;
    let current = read(database, name, session).await?;
    replace_gate_policy(
        database,
        name,
        expected_revision,
        revision,
        policy,
        current,
        session,
    )
    .await
    .map_err(gate_error)
}

fn gate_error(error: GateWriteError) -> TransactionLogError {
    match error {
        GateWriteError::Domain(error) => TransactionLogError::Domain(error),
        GateWriteError::Driver(error) => TransactionLogError::Driver(error),
    }
}

#[cfg(test)]
use cma_core_store::agent_log_storage::rollout_policy::{cohort_bucket, MAX_POLICY_JSON};

#[cfg(test)]
#[path = "writer_gate_tests.rs"]
mod tests;

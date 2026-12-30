//! Durable, independent rollout cohorts. Publication admission writes the same
//! gate document as closure, so a stale process cannot admit through an old read.
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Database,
};

use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::sandbox_mongo::is_duplicate_key;

pub(in crate::store) use cma_core_store::agent_log_storage::{
    publication_admission::{GateName, GateProof},
    rollout_policy::{GateRecord, Policy},
    AGENT_LOG_GATES as COLLECTION,
};
use cma_core_store::{
    agent_log_reader_rules::{
        gate_admission, gate_policy_matches, gate_successor_revision, gate_write_matched,
        GateAdmission,
    },
    agent_log_storage::{
        fence_agent_log_gate, insert_agent_log_gate, replace_agent_log_gate,
        rollout_policy::invalid,
    },
};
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
    let selected = gate.policy.selects(
        agent.id.as_str(),
        agent.owner.as_str(),
        &super::digest::incarnation(agent),
    );
    match gate_admission(selected, gate.admission_fence) {
        GateAdmission::Closed => return Ok(None),
        GateAdmission::Exhausted => {
            return Err(SandboxStoreError::Unavailable(
                "Agent log gate admission fence exhausted".into(),
            )
            .into());
        }
        GateAdmission::Fence => {}
    }
    let result = fence_agent_log_gate(
        database,
        name.as_str(),
        gate.revision,
        gate.admission_fence,
        session,
    )
    .await
    .map_err(TransactionLogError::Driver)?;
    if !gate_write_matched(result.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(Some(GateProof {
        name,
        revision: gate.revision,
    }))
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
    let (observed_revision, seed) = current.as_ref().map_or((0, ""), |gate| {
        (gate.revision, gate.policy.cohort_seed.as_str())
    });
    if !gate_policy_matches(
        observed_revision,
        expected_revision,
        seed,
        &policy.cohort_seed,
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let next = GateRecord {
        name,
        format_version: 1,
        revision,
        admission_fence: current.as_ref().map_or(0, |gate| gate.admission_fence),
        policy,
        slots: current
            .as_ref()
            .map_or_else(Vec::new, |gate| gate.slots.clone()),
    };
    let row = bson::serialize_to_document(&next).map_err(|_| invalid())?;
    if let Some(current) = current {
        let result = replace_agent_log_gate(
            database,
            name.as_str(),
            expected_revision,
            current.admission_fence,
            row,
            session,
        )
        .await
        .map_err(TransactionLogError::Driver)?;
        if !gate_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
    } else {
        insert_agent_log_gate(database, row, session)
            .await
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    TransactionLogError::Domain(SandboxStoreError::Conflict)
                } else {
                    TransactionLogError::Driver(error)
                }
            })?;
    }
    Ok(next)
}

#[cfg(test)]
use cma_core_store::agent_log_storage::rollout_policy::{cohort_bucket, MAX_POLICY_JSON};

#[cfg(test)]
#[path = "writer_gate_tests.rs"]
mod tests;

//! Durable, independent rollout cohorts. Publication admission writes the same
//! gate document as closure, so a stale process cannot admit through an old read.
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

use super::TransactionLogError;
use cma_kit_mongo::transactions::is_duplicate_key;

pub use crate::agent_log_storage::{
    publication_admission::{GateName, GateProof},
    AGENT_LOG_GATES as COLLECTION,
};
use crate::{
    agent_log_reader_rules::{
        gate_admission, gate_policy_matches, gate_successor_revision, gate_write_matched,
        GateAdmission,
    },
    agent_log_storage::{fence_agent_log_gate, insert_agent_log_gate, replace_agent_log_gate},
};
#[path = "writer_gate_slots.rs"]
pub mod slots;
const MAX_COHORT: usize = 64;
const MAX_POLICY_JSON: usize = 48 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub enabled: bool,
    pub agents: Vec<String>,
    pub owners: Vec<String>,
    pub cohort_seed: String,
    pub basis_points: u16,
}

impl Policy {
    // formal: open — Keep exact policy JSON bound and decoding/validation refusal.
    pub fn parse(json: &str) -> Result<Self, SandboxStoreError> {
        if json.len() > MAX_POLICY_JSON {
            return Err(invalid());
        }
        let policy: Self = serde_json::from_str(json).map_err(|_| invalid())?;
        policy.validate()?;
        Ok(policy)
    }

    // formal: open — Validate exact policy cohort entries, seed, percentages and enablement.
    fn validate(&self) -> Result<(), SandboxStoreError> {
        let count = self
            .agents
            .len()
            .checked_add(self.owners.len())
            .ok_or_else(invalid)?;
        if count > MAX_COHORT
            || self.basis_points > 10_000
            || self.cohort_seed.len() > 128
            || self
                .cohort_seed
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || (self.basis_points > 0 && self.cohort_seed.is_empty())
            || (self.enabled && count == 0 && self.basis_points == 0)
        {
            return Err(invalid());
        }
        for group in [&self.agents, &self.owners] {
            let mut seen = HashSet::new();
            for id in group {
                if id.is_empty()
                    || id.len() > 512
                    || id == "*"
                    || id.chars().any(|c| c.is_control() || c.is_whitespace())
                    || !seen.insert(id)
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    // formal: open — Apply recovery-specific restrictions after shared policy validation.
    fn validate_for(&self, name: GateName) -> Result<(), SandboxStoreError> {
        self.validate()?;
        if name == GateName::CapacityRecovery
            && (!self.owners.is_empty() || self.basis_points != 0 || !self.cohort_seed.is_empty())
        {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: open — Admit only the exact named subject or deterministic cohort.
    pub fn selects(&self, agent_id: &str, owner: &str, incarnation: &str) -> bool {
        self.enabled
            && (self.agents.iter().any(|id| id == agent_id)
                || self.owners.iter().any(|id| id == owner)
                || (self.basis_points > 0
                    && cohort_bucket(&self.cohort_seed, agent_id, incarnation) < self.basis_points))
    }
}

/// Stable across processes and releases, and bound to the original creation.
// formal: open — Preserve exact digest inputs and big-endian cohort projection.
pub fn cohort_bucket(seed: &str, agent: &str, incarnation: &str) -> u16 {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent-log.cohort.v1\0");
    for field in [seed, agent, incarnation] {
        super::digest::field(&mut hash, field.as_bytes());
    }
    let bytes: [u8; 32] = hash.finalize().into();
    // A fixed big-endian 64-bit prefix makes membership portable. Modulo bias
    // is < 1 / 2^64 and does not depend on process-random map hashing.
    (u64::from_be_bytes(bytes[..8].try_into().expect("eight digest bytes")) % 10_000) as u16
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateRecord {
    #[serde(rename = "_id")]
    pub name: GateName,
    pub format_version: i64,
    pub revision: i64,
    pub admission_fence: i64,
    pub policy: Policy,
    pub slots: Vec<slots::Slot>,
}

impl GateRecord {
    // formal: open — Validate canonical gate document widths, identity and persisted slots.
    pub fn read(name: GateName, document: Document) -> Result<Self, SandboxStoreError> {
        for field in ["format_version", "revision", "admission_fence"] {
            document.get_i64(field).map_err(|_| invalid())?;
        }
        let gate: Self = bson::deserialize_from_document(document).map_err(|_| invalid())?;
        if gate.name != name
            || gate.format_version != 1
            || gate.revision < 1
            || gate.admission_fence < 0
        {
            return Err(invalid());
        }
        gate.policy.validate_for(name)?;
        slots::validate(&gate)?;
        Ok(gate)
    }
}

// formal: open — Preserve same-session budgeted gate lookup and decode.
pub async fn read(
    database: &Database,
    name: GateName,
    session: &mut ClientSession,
) -> Result<Option<GateRecord>, TransactionLogError> {
    crate::stale_turns::proof_budget::find_with_proof_budget(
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

// formal: open — Require both applicable gates in the original observation order.
pub async fn selects_pending_worker(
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
// formal: open — Fence an eligible gate at its exact observed revision and admission fence.
pub async fn select_and_fence(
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
// formal: open — Preserve operator policy CAS, cohort seed and admitted slots.
pub async fn replace(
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

// formal: no decision — Construct the original gate corruption error.
fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("Agent log rollout gate has an invalid format or cohort".into())
}

#[cfg(test)]
#[path = "writer_gate_tests.rs"]
mod tests;

//! Durable, independent rollout cohorts. Publication admission writes the same
//! gate document as closure, so a stale process cannot admit through an old read.
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::TransactionLogError;
use cma_kit_mongo::transactions::is_duplicate_key;

pub use crate::agent_log_storage::{
    publication_admission::{GateName, GateProof},
    AGENT_LOG_GATES as COLLECTION,
};
use crate::{
    agent_log_reader_rules::{gate_successor_revision, gate_write_matched},
    agent_log_storage::{fence_agent_log_gate, insert_agent_log_gate, replace_agent_log_gate},
};
#[doc(hidden)]
#[path = "writer_gate_rules.rs"]
pub mod rules;
#[path = "writer_gate_slots.rs"]
pub mod slots;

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
    // formal: core — Bound the original JSON before validating decoded policy. | JSON codec | Decode exactly once after the byte limit, then validate the policy. | agent_log_segments::writer_gate::rules::policy_json_fits
    pub fn parse(json: &str) -> Result<Self, SandboxStoreError> {
        if !rules::policy_json_fits(json.as_bytes()) {
            return Err(invalid());
        }
        let policy: Self = serde_json::from_str(json).map_err(|_| invalid())?;
        policy.validate()?;
        Ok(policy)
    }

    // formal: core — Validate exact policy cohort entries, seed, percentages and enablement. | Domain error | Use the original corruption error. | agent_log_segments::writer_gate::rules::policy_valid
    fn validate(&self) -> Result<(), SandboxStoreError> {
        if !rules::policy_valid(
            self.enabled,
            &self.agents,
            &self.owners,
            &self.cohort_seed,
            self.basis_points,
        ) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: core — Apply recovery restrictions after shared policy validation. | Domain error | Use the original corruption error. | agent_log_segments::writer_gate::rules::policy_scope_valid
    fn validate_for(&self, name: GateName) -> Result<(), SandboxStoreError> {
        self.validate()?;
        if !rules::policy_scope_valid(name, &self.owners, &self.cohort_seed, self.basis_points) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: core — Admit only an exact named subject or its cohort. | Stored policy | Ask the cohort only when the policy selects it by seed. | agent_log_segments::writer_gate::rules::cohort_selection
    pub fn selects(&self, agent_id: &str, owner: &str, incarnation: &str) -> bool {
        match rules::cohort_selection(
            self.enabled,
            &self.agents,
            &self.owners,
            &self.cohort_seed,
            agent_id,
            owner,
            incarnation,
            self.basis_points,
        ) {
            rules::CohortSelection::Excluded => false,
            rules::CohortSelection::Named => true,
            rules::CohortSelection::Bucket {
                seed,
                agent,
                incarnation,
                basis_points,
            } => cohort_admits(seed, agent, incarnation, basis_points),
        }
    }
}

// formal: core — Admit the share of cohort buckets that the policy names. | SHA-256 | Compare the bucket of this creation with the configured basis points. | agent_log_segments::writer_gate::rules::cohort_threshold
fn cohort_admits(seed: &str, agent: &str, incarnation: &str, basis_points: u16) -> bool {
    rules::cohort_threshold(cohort_bucket(seed, agent, incarnation), basis_points)
}

/// Stable across processes and releases, and bound to the original creation.
// formal: core — Project the cohort digest to its big-endian bucket. | SHA-256 | Hash the seed, Agent and incarnation first. | agent_log_segments::writer_gate::rules::cohort_digest_bucket
pub fn cohort_bucket(seed: &str, agent: &str, incarnation: &str) -> u16 {
    let bytes = cohort_digest(seed, agent, incarnation);
    // A fixed big-endian 64-bit prefix makes membership portable. Modulo bias
    // is < 1 / 2^64 and does not depend on process-random map hashing.
    rules::cohort_digest_bucket(&bytes)
}

// formal: core — Hash the cohort domain and its fields in order. | SHA-256 | Frame each field with its length. | agent_log_segments::writer_gate::rules::cohort_hash_fields
fn cohort_digest(seed: &str, agent: &str, incarnation: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    let (domain, fields) = rules::cohort_hash_fields(seed, agent, incarnation);
    hash.update(domain.as_bytes());
    for field in fields {
        super::digest::field(&mut hash, field.as_bytes());
    }
    hash.finalize().into()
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
    // formal: core — Accept only the exact decoded gate. | BSON codec | Check the integer widths before decoding, then the policy and the slots. Each of these checks names its own rule. | agent_log_segments::writer_gate::rules::gate_record_valid
    pub fn read(name: GateName, document: Document) -> Result<Self, SandboxStoreError> {
        check_integer_fields(&document)?;
        let gate: Self = bson::deserialize_from_document(document).map_err(|_| invalid())?;
        if !rules::gate_record_valid(
            name,
            gate.name,
            gate.format_version,
            gate.revision,
            gate.admission_fence,
        ) {
            return Err(invalid());
        }
        gate.policy.validate_for(name)?;
        slots::validate(&gate)?;
        Ok(gate)
    }
}

// formal: core — Require each planned gate field at its Int64 width. | BSON | Report a missing or different width as corrupt. | agent_log_segments::writer_gate::rules::gate_integer_fields
fn check_integer_fields(document: &Document) -> Result<(), SandboxStoreError> {
    for field in rules::gate_integer_fields() {
        document.get_i64(field).map_err(|_| invalid())?;
    }
    Ok(())
}

// formal: core — Accept a gate write only when it matched one row. | MongoDB update result | Report any other count as a conflict. | agent_log_reader_rules::gate_write_matched
fn confirm_write(matched: u64) -> Result<(), SandboxStoreError> {
    if !gate_write_matched(matched) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: core — Read the exact gate with the caller's session and active read budget. | MongoDB driver | Encode the lookup plan and validate the returned row. | agent_log_segments::writer_gate::rules::gate_lookup
pub async fn read(
    database: &Database,
    name: GateName,
    session: &mut ClientSession,
) -> Result<Option<GateRecord>, TransactionLogError> {
    let plan = rules::gate_lookup(name);
    crate::stale_turns::proof_budget::find_with_proof_budget(
        &database.collection::<Document>(plan.collection),
        doc! { (plan.id_field): plan.name.as_str() },
        session,
        plan.snapshot,
    )
    .await
    .map_err(TransactionLogError::Driver)?
    .map(|row| GateRecord::read(plan.name, row))
    .transpose()
    .map_err(Into::into)
}

// formal: core — Continue only past a stored gate that admits this Agent. | MongoDB driver | Read the gate and apply its policy to the original creation. | agent_log_segments::writer_gate::rules::pending_gate_continues
async fn pending_gate_open(
    database: &Database,
    name: GateName,
    agent: &Agent,
    incarnation: &str,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    let selected = read(database, name, session).await?.map(|gate| {
        gate.policy
            .selects(agent.id.as_str(), agent.owner.as_str(), incarnation)
    });
    Ok(rules::pending_gate_continues(selected))
}

// formal: core — Ask both gates of a pending worker in the original order. | MongoDB driver | Stop at the first gate that does not admit the Agent. | agent_log_segments::writer_gate::rules::pending_gate_order
pub async fn selects_pending_worker(
    database: &Database,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    let incarnation = super::incarnation(agent);
    for name in rules::pending_gate_order() {
        if !pending_gate_open(database, name, agent, &incarnation, session).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Absence is closed. A successfully selected gate must be write-fenced in the
/// transaction that inserts the exact immutable publication admission.
// formal: core — Fence an eligible gate at its exact observed revision and admission fence. | MongoDB driver | Write the planned fence on the caller's session; confirm_write requires the matched row. | agent_log_segments::writer_gate::rules::gate_fence_plan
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
    let (proof, admission_fence) =
        match rules::gate_fence_plan(gate.name, selected, gate.revision, gate.admission_fence) {
            rules::FencePlan::Closed => return Ok(None),
            rules::FencePlan::Exhausted => {
                return Err(SandboxStoreError::Unavailable(
                    "Agent log gate admission fence exhausted".into(),
                )
                .into());
            }
            rules::FencePlan::Write {
                proof,
                admission_fence,
            } => (proof, admission_fence),
        };
    let result = fence_agent_log_gate(
        database,
        proof.name.as_str(),
        proof.revision,
        admission_fence,
        session,
    )
    .await
    .map_err(TransactionLogError::Driver)?;
    confirm_write(result.matched_count)?;
    Ok(Some(proof))
}

/// Explicit operator CAS, never a process-startup rewrite of durable policy.
/// The caller commits this transaction with the normal unknown-outcome rules.
// formal: core — Preserve operator policy CAS, cohort seed and admitted slots. | BSON and MongoDB | Apply the planned insert or replacement on the caller's session. The next revision and the matched row name their own rules. | agent_log_segments::writer_gate::rules::gate_replacement_plan
pub async fn replace(
    database: &Database,
    name: GateName,
    expected_revision: i64,
    policy: Policy,
    session: &mut ClientSession,
) -> Result<GateRecord, TransactionLogError> {
    policy.validate_for(name)?;
    let revision = successor_revision(expected_revision)?;
    let current = read(database, name, session).await?;
    let current = current.as_ref().map(|gate| rules::CurrentGate {
        revision: gate.revision,
        seed: &gate.policy.cohort_seed,
        admission_fence: gate.admission_fence,
        slots: &gate.slots,
    });
    let plan = rules::gate_replacement_plan(expected_revision, &policy.cohort_seed, current)
        .ok_or(SandboxStoreError::Conflict)?;
    let next = GateRecord {
        name,
        format_version: 1,
        revision,
        admission_fence: plan.admission_fence,
        policy,
        slots: plan.slots.to_vec(),
    };
    let row = bson::serialize_to_document(&next).map_err(|_| invalid())?;
    if let Some((incumbent_revision, incumbent_fence)) = plan.incumbent {
        let result = replace_agent_log_gate(
            database,
            name.as_str(),
            incumbent_revision,
            incumbent_fence,
            row,
            session,
        )
        .await
        .map_err(TransactionLogError::Driver)?;
        confirm_write(result.matched_count)?;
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

// formal: core — Take the revision after the operator's expected one. | Operator input | Report a revision without a successor as a conflict. | agent_log_reader_rules::gate_successor_revision
fn successor_revision(expected: i64) -> Result<i64, SandboxStoreError> {
    gate_successor_revision(expected).ok_or(SandboxStoreError::Conflict)
}

// formal: no decision — Construct the original gate corruption error.
fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("Agent log rollout gate has an invalid format or cohort".into())
}

#[cfg(test)]
#[path = "writer_gate_tests.rs"]
mod tests;

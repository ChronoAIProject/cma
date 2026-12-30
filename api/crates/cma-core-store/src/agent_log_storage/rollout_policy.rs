//! Stored rollout policies, cohort selection and the preparation capacity of each gate.

use std::collections::HashSet;

use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{self, Document},
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    fence_agent_log_gate, insert_agent_log_gate,
    publication_admission::{GateName, GateProof},
    replace_agent_log_gate,
    rollout_slots::Slot,
};
use crate::{
    agent_log_reader_rules::{
        carried_gate_fence, gate_admission, gate_policy_matches, gate_write_matched,
        rollout_bucket_selected, rollout_choice, rollout_cohort_fits_gate,
        rollout_gate_record_valid, rollout_policy_fits, rollout_policy_id_fits,
        rollout_policy_json_fits, rollout_slot_capacity, rollout_slot_record_valid, GateAdmission,
        RolloutChoice,
    },
    agent_log_segments::digest,
};

pub use crate::agent_log_reader_rules::MAX_POLICY_JSON;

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
    // formal: blocked — Check the input limit, serde shape and the verified rollout bounds. | JSON | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
    pub fn parse(json: &str) -> Result<Self, SandboxStoreError> {
        if !rollout_policy_json_fits(json.len()) {
            return Err(invalid());
        }
        let policy: Self = serde_json::from_str(json).map_err(|_| invalid())?;
        policy.validate()?;
        Ok(policy)
    }

    // formal: blocked — Scan Unicode and uniqueness after the verified policy bounds. | Unicode and HashSet | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !rollout_policy_fits(
            (self.agents.len(), self.owners.len()),
            self.enabled,
            self.cohort_seed.len(),
            self.basis_points,
        ) || self
            .cohort_seed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(invalid());
        }
        for group in [&self.agents, &self.owners] {
            let mut seen = HashSet::new();
            for id in group {
                if !rollout_policy_id_fits(id)
                    || id.chars().any(|c| c.is_control() || c.is_whitespace())
                    || !seen.insert(id)
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    // formal: blocked — Validate stored JSON fields and bind the gate name to the verified restriction. | Unicode and HashSet | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
    pub fn validate_for(&self, name: GateName) -> Result<(), SandboxStoreError> {
        self.validate()?;
        if !rollout_cohort_fits_gate(
            name == GateName::CapacityRecovery,
            self.owners.len(),
            self.cohort_seed.len(),
            self.basis_points,
        ) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: blocked — Supply exact membership and the original digest bucket to the verified selection. | SHA-256 and iterators | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
    pub fn selects(&self, agent_id: &str, owner: &str, incarnation: &str) -> bool {
        let explicit = self.enabled
            && (self.agents.iter().any(|id| id == agent_id)
                || self.owners.iter().any(|id| id == owner));
        match rollout_choice(self.enabled, explicit, self.basis_points) {
            RolloutChoice::Refused => false,
            RolloutChoice::Selected => true,
            RolloutChoice::Bucket => rollout_bucket_selected(
                cohort_bucket(&self.cohort_seed, agent_id, incarnation),
                self.basis_points,
            ),
        }
    }
}

/// Stable across processes and releases, and bound to the original creation.
// formal: blocked — Hash the original ordered length-prefixed fields and use the fixed leading eight bytes. | SHA-256 | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
pub fn cohort_bucket(seed: &str, agent: &str, incarnation: &str) -> u16 {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent-log.cohort.v1\0");
    for field in [seed, agent, incarnation] {
        digest::field(&mut hash, field.as_bytes());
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
    pub slots: Vec<Slot>,
}

impl GateRecord {
    // formal: blocked — Decode the original BSON format and delegate the header bounds. | BSON | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
    pub fn read(name: GateName, document: Document) -> Result<Self, SandboxStoreError> {
        for field in ["format_version", "revision", "admission_fence"] {
            document.get_i64(field).map_err(|_| invalid())?;
        }
        let gate: Self = bson::deserialize_from_document(document).map_err(|_| invalid())?;
        if !rollout_gate_record_valid(
            gate.name == name,
            gate.format_version,
            gate.revision,
            gate.admission_fence,
        ) {
            return Err(invalid());
        }
        gate.policy.validate_for(name)?;
        validate_slots(&gate)?;
        Ok(gate)
    }
}

// formal: blocked — Preserve unique holders and fences along with the verified slot bounds. | BSON and HashSet | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
pub fn validate_slots(gate: &GateRecord) -> Result<(), SandboxStoreError> {
    let mut holders = HashSet::new();
    let mut fences = HashSet::new();
    if gate.slots.len() > rollout_slot_capacity(gate.name == GateName::CapacityRecovery)
        || gate.slots.iter().any(|slot| {
            !rollout_slot_record_valid(
                slot.holder.len(),
                digest::valid_digest(&slot.fingerprint),
                slot.fence,
                gate.admission_fence,
                slot.expires_at.timestamp_millis(),
            ) || !holders.insert(&slot.holder)
                || !fences.insert(slot.fence)
        })
    {
        return Err(invalid());
    }
    Ok(())
}

// formal: blocked — Create the fixed original corruption error. | Error allocation | agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("Agent log rollout gate has an invalid format or cohort".into())
}

#[derive(Debug)]
pub enum GateWriteError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for GateWriteError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

/// Write-fence a selected gate in the unchanged caller transaction.
// formal: blocked — Observe the stored cohort and apply the verified fence decision and acknowledgment. | MongoDB driver and Agent | gates_default_closed_and_stale_snapshot_cannot_admit_after_closure
pub async fn fence_selected_gate(
    database: &Database,
    name: GateName,
    gate: &GateRecord,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<GateProof>, GateWriteError> {
    let selected = gate.policy.selects(
        agent.id.as_str(),
        agent.owner.as_str(),
        &digest::incarnation(agent),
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
    .map_err(GateWriteError::Driver)?;
    if !gate_write_matched(result.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(Some(GateProof {
        name,
        revision: gate.revision,
    }))
}

/// Construct the original stored gate while retaining its issued fences and slots.
// formal: blocked — Copy the existing slot records and use the verified admission fence. | BSON policy and slots | agent_log_strand_c::rollout_gate_preserves_admission_and_replacement_boundaries
pub fn successor_gate(
    name: GateName,
    revision: i64,
    policy: Policy,
    current: Option<&GateRecord>,
) -> GateRecord {
    GateRecord {
        name,
        format_version: 1,
        revision,
        admission_fence: carried_gate_fence(current.map(|gate| gate.admission_fence)),
        policy,
        slots: current.map_or_else(Vec::new, |gate| gate.slots.clone()),
    }
}

/// Apply the operator's original gate CAS to the observed row.
// formal: blocked — Serialize and insert or replace in the caller session with the original error classes. | BSON and MongoDB driver | gates_default_closed_and_stale_snapshot_cannot_admit_after_closure
pub async fn replace_gate_policy(
    database: &Database,
    name: GateName,
    expected_revision: i64,
    revision: i64,
    policy: Policy,
    current: Option<GateRecord>,
    session: &mut ClientSession,
) -> Result<GateRecord, GateWriteError> {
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
    let next = successor_gate(name, revision, policy, current.as_ref());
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
        .map_err(GateWriteError::Driver)?;
        if !gate_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
    } else {
        insert_agent_log_gate(database, row, session)
            .await
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    GateWriteError::Domain(SandboxStoreError::Conflict)
                } else {
                    GateWriteError::Driver(error)
                }
            })?;
    }
    Ok(next)
}

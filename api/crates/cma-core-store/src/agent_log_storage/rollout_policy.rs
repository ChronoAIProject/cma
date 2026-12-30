//! Stored rollout policies, cohort selection and the preparation capacity of each gate.

use std::collections::HashSet;

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, Document};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{publication_admission::GateName, rollout_slots::Slot};
use crate::agent_log_segments::digest;

const MAX_COHORT: usize = 64;
pub const MAX_POLICY_JSON: usize = 48 * 1024;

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
    pub fn parse(json: &str) -> Result<Self, SandboxStoreError> {
        if json.len() > MAX_POLICY_JSON {
            return Err(invalid());
        }
        let policy: Self = serde_json::from_str(json).map_err(|_| invalid())?;
        policy.validate()?;
        Ok(policy)
    }

    pub fn validate(&self) -> Result<(), SandboxStoreError> {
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

    pub fn validate_for(&self, name: GateName) -> Result<(), SandboxStoreError> {
        self.validate()?;
        if name == GateName::CapacityRecovery
            && (!self.owners.is_empty() || self.basis_points != 0 || !self.cohort_seed.is_empty())
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn selects(&self, agent_id: &str, owner: &str, incarnation: &str) -> bool {
        self.enabled
            && (self.agents.iter().any(|id| id == agent_id)
                || self.owners.iter().any(|id| id == owner)
                || (self.basis_points > 0
                    && cohort_bucket(&self.cohort_seed, agent_id, incarnation) < self.basis_points))
    }
}

/// Stable across processes and releases, and bound to the original creation.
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
        validate_slots(&gate)?;
        Ok(gate)
    }
}

pub fn slot_limit(name: GateName) -> usize {
    match name {
        GateName::Segments => 2,
        GateName::CapacityRecovery => 1,
    }
}

pub fn validate_slots(gate: &GateRecord) -> Result<(), SandboxStoreError> {
    let mut holders = HashSet::new();
    let mut fences = HashSet::new();
    if gate.slots.len() > slot_limit(gate.name)
        || gate.slots.iter().any(|slot| {
            slot.holder.is_empty()
                || slot.holder.len() > 1200
                || !digest::valid_digest(&slot.fingerprint)
                || slot.fence < 1
                || slot.fence > gate.admission_fence
                || slot.expires_at.timestamp_millis() <= 0
                || !holders.insert(&slot.holder)
                || !fences.insert(slot.fence)
        })
    {
        return Err(invalid());
    }
    Ok(())
}

pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("Agent log rollout gate has an invalid format or cohort".into())
}

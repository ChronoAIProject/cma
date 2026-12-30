//! Durable evidence of admission for one exact Agent log publication.

use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent},
    seconds_from_rfc3339,
};
use mongodb::{
    bson::{self, Binary, Document},
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};

use crate::agent_log_segments::{corrupt, digest, required_nullable, MAX_SEQUENCE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateName {
    #[serde(rename = "agent_log_segments_v1")]
    Segments,
    #[serde(rename = "agent_log_capacity_recovery_v1")]
    CapacityRecovery,
}

impl GateName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Segments => "agent_log_segments_v1",
            Self::CapacityRecovery => "agent_log_capacity_recovery_v1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateProof {
    pub name: GateName,
    pub revision: i64,
}

/// Allocate before retry; retain with the durable command/work attempt. Mutable
/// lease or head state must not enter the original request fingerprint.
#[derive(Debug, Clone)]
pub struct PublicationIdentity {
    pub key: String,
    pub fingerprint: Binary,
    pub appended_at: String,
}

impl PublicationIdentity {
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if self.key.is_empty()
            || self.key.len() > 512
            || !digest::valid_digest(&self.fingerprint)
            || self.appended_at.len() > 64
            || seconds_from_rfc3339(&self.appended_at).is_none()
        {
            return Err(corrupt());
        }
        Ok(())
    }
}

pub fn publication_identity(agent: &str, incarnation: &str, key: &str) -> String {
    format!("{}:{agent}:{incarnation}:{}:{key}", agent.len(), key.len())
}

pub const ADMISSIONS: &str = "agent_log_admissions";
pub const PENDING_WORKER_PREFIX: &str = "pending-worker:v1:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionKind {
    Activation,
    Rollover,
    CapacityRecovery,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admission {
    #[serde(rename = "_id")]
    pub id: String,
    pub format_version: i64,
    pub agent_id: String,
    pub incarnation: String,
    pub owner: String,
    pub publication_key: String,
    pub fingerprint: Binary,
    pub appended_at: String,
    pub expected_agent_revision: i64,
    pub expected_seq: i64,
    pub admitted_at: String,
    pub kind: AdmissionKind,
    pub writer_gate: GateProof,
    #[serde(deserialize_with = "required_nullable")]
    pub recovery_gate: Option<GateProof>,
}

impl Admission {
    pub fn read(row: Document) -> Result<Self, SandboxStoreError> {
        for field in ["format_version", "expected_agent_revision", "expected_seq"] {
            row.get_i64(field).map_err(|_| corrupt())?;
        }
        let value: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        value.validate()?;
        Ok(value)
    }

    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if self.format_version != 1
            || self.agent_id.is_empty()
            || self.agent_id.len() > 512
            || self.incarnation.len() != 64
            || self.owner.is_empty()
            || self.owner.len() > 512
            || self.publication_key.is_empty()
            || self.publication_key.len() > 512
            || self.id
                != publication_identity(&self.agent_id, &self.incarnation, &self.publication_key)
            || !digest::valid_digest(&self.fingerprint)
            || self.appended_at.len() > 64
            || seconds_from_rfc3339(&self.appended_at).is_none()
            || self.expected_agent_revision < 0
            || !(0..=MAX_SEQUENCE).contains(&self.expected_seq)
            || seconds_from_rfc3339(&self.admitted_at).is_none()
            || self.writer_gate.name != GateName::Segments
            || self.writer_gate.revision < 1
            || (self.kind == AdmissionKind::CapacityRecovery) != self.recovery_gate.is_some()
            || self
                .recovery_gate
                .is_some_and(|proof| proof.name != GateName::CapacityRecovery || proof.revision < 1)
        {
            return Err(corrupt());
        }
        Ok(())
    }

    /// This proves only the original cohort admission of one logical request.
    /// Before publishing, the caller must check the immutable completed receipt
    /// and validate today's domain, lineage and lease authority in its existing
    /// transaction. A known-aborted attempt may replan after a lease or sequence
    /// advance, keeping the same request fingerprint and timestamp. Inserting
    /// the unique result receipt with the batch consumes this finite exception.
    pub fn permits(
        &self,
        agent: &Agent,
        operation: &PublicationIdentity,
        kind: AdmissionKind,
    ) -> Result<(), SandboxStoreError> {
        self.validate()?;
        operation.validate()?;
        if self.agent_id != agent.id.as_str()
            || self.incarnation != digest::incarnation(agent)
            || self.owner != agent.owner.as_str()
            || self.publication_key != operation.key
            || self.fingerprint != operation.fingerprint
            || self.appended_at != operation.appended_at
            || self.kind != kind
            || agent.revision < self.expected_agent_revision as u64
            || agent.conversation.last_seq < self.expected_seq as u64
            || agent.revision > i64::MAX as u64
            || agent.conversation.last_seq > MAX_SEQUENCE as u64
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

/// Insert one immutable receipt in the session that fenced its required gates.
// formal: blocked — Preserve the unique insert in the caller's transaction. | MongoDB driver | recovery_admission_requires_both_independent_cohorts_and_aborts_all_fences
pub async fn insert_admission(
    database: &Database,
    row: Document,
    session: &mut ClientSession,
) -> mongodb::error::Result<mongodb::results::InsertOneResult> {
    database
        .collection::<Document>(ADMISSIONS)
        .insert_one(row)
        .session(session)
        .await
}

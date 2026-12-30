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

use crate::{
    agent_log_reader_rules::{
        admission_bson_positions, admission_gate_evidence_valid, classify_admission_read,
        publication_admission_fits, publication_permit_valid, publication_request_fits,
        AdmissionRead, AdmissionRecordBounds, PublicationBinding,
    },
    agent_log_segments::{corrupt, digest, required_nullable, MAX_SEQUENCE},
};

pub const PENDING_WORKER_PREFIX: &str =
    match std::str::from_utf8(&crate::agent_log_reader_rules::PENDING_WORKER_PREFIX_BYTES) {
        Ok(prefix) => prefix,
        Err(_) => panic!("pending worker namespace must be valid UTF-8"),
    };

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateName {
    #[serde(rename = "agent_log_segments_v1")]
    Segments,
    #[serde(rename = "agent_log_capacity_recovery_v1")]
    CapacityRecovery,
}

impl GateName {
    // formal: no decision — The two unit variants have distinct fixed storage tags.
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
    // formal: blocked — Check the verified request bounds, BSON digest and RFC3339 timestamp. | BSON and timestamp parsing | agent_log_strand_c::publication_admission_preserves_the_wire_record
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !publication_request_fits(self.key.len(), self.appended_at.len())
            || !digest::valid_digest(&self.fingerprint)
            || seconds_from_rfc3339(&self.appended_at).is_none()
        {
            return Err(corrupt());
        }
        Ok(())
    }
}

// formal: blocked — Encode the unchanged decimal byte lengths and verbatim fields. | Rust formatting | agent_log_strand_c::publication_admission_preserves_the_wire_record
pub fn publication_identity(agent: &str, incarnation: &str, key: &str) -> String {
    format!("{}:{agent}:{incarnation}:{}:{key}", agent.len(), key.len())
}

pub const ADMISSIONS: &str = "agent_log_admissions";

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
    /// Construct and validate the immutable admission after its gates have been fenced.
    // formal: blocked — Observe the Agent and encode its original admission fields. | Agent, digest and BSON | agent_log_strand_c::publication_admission_preserves_the_wire_record
    pub fn new(
        agent: &Agent,
        operation: &PublicationIdentity,
        kind: AdmissionKind,
        admitted_at: &str,
        writer_gate: GateProof,
        recovery_gate: Option<GateProof>,
    ) -> Result<Self, SandboxStoreError> {
        let (expected_agent_revision, expected_seq) =
            admission_bson_positions(agent.revision, agent.conversation.last_seq)
                .ok_or_else(corrupt)?;
        let value = Self {
            id: publication_identity(
                agent.id.as_str(),
                &digest::incarnation(agent),
                &operation.key,
            ),
            format_version: 1,
            agent_id: agent.id.0.clone(),
            incarnation: digest::incarnation(agent),
            owner: agent.owner.as_str().into(),
            publication_key: operation.key.clone(),
            fingerprint: operation.fingerprint.clone(),
            appended_at: operation.appended_at.clone(),
            expected_agent_revision,
            expected_seq,
            admitted_at: admitted_at.into(),
            kind,
            writer_gate,
            recovery_gate,
        };
        value.validate()?;
        Ok(value)
    }

    /// Decode the durable row before matching it to the requested publication.
    // formal: blocked — Decode the retained BSON and map its verified binding to the existing refusal. | BSON | agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
    pub fn read_bound(
        row: Document,
        agent: &Agent,
        incarnation: &str,
        operation: &PublicationIdentity,
    ) -> Result<Self, SandboxStoreError> {
        let admission = Self::read(row)?;
        match admission.binding(agent, incarnation, operation) {
            AdmissionRead::Current => Ok(admission),
            AdmissionRead::Corrupt => Err(corrupt()),
            AdmissionRead::Conflict => Err(SandboxStoreError::Conflict),
        }
    }

    // formal: blocked — Require BSON Int64 fields and the original explicit nullable recovery proof. | BSON decode | agent_log_strand_c::publication_admission_preserves_the_wire_record
    pub fn read(row: Document) -> Result<Self, SandboxStoreError> {
        for field in ["format_version", "expected_agent_revision", "expected_seq"] {
            row.get_i64(field).map_err(|_| corrupt())?;
        }
        let value: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        value.validate()?;
        Ok(value)
    }

    // formal: blocked — Observe the exact stored identity, digest and parsed times for the verified shape. | BSON and timestamp parsing | agent_log_strand_c::publication_admission_preserves_the_wire_record
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        let bounds = AdmissionRecordBounds {
            format: self.format_version,
            agent_bytes: self.agent_id.len(),
            incarnation_bytes: self.incarnation.len(),
            owner_bytes: self.owner.len(),
            agent_revision: self.expected_agent_revision,
            sequence: self.expected_seq,
        };
        if !publication_admission_fits(&bounds, MAX_SEQUENCE)
            || !publication_request_fits(self.publication_key.len(), self.appended_at.len())
            || self.id
                != publication_identity(&self.agent_id, &self.incarnation, &self.publication_key)
            || !digest::valid_digest(&self.fingerprint)
            || seconds_from_rfc3339(&self.appended_at).is_none()
            || seconds_from_rfc3339(&self.admitted_at).is_none()
            || !admission_gate_evidence_valid(
                (
                    self.writer_gate.name == GateName::Segments,
                    self.writer_gate.revision,
                ),
                self.kind == AdmissionKind::CapacityRecovery,
                self.recovery_gate
                    .map(|proof| (proof.name == GateName::CapacityRecovery, proof.revision)),
            )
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
    // formal: blocked — Verify original Agent/digest binding and the checked revision and sequence bounds. | Agent and BSON | closed_gate_recovers_one_exact_admission_without_admitting_a_new_batch
    pub fn permits(
        &self,
        agent: &Agent,
        operation: &PublicationIdentity,
        kind: AdmissionKind,
    ) -> Result<(), SandboxStoreError> {
        self.validate()?;
        operation.validate()?;
        let binding = self.binding(agent, &digest::incarnation(agent), operation);
        let same_operation = binding == AdmissionRead::Current && self.kind == kind;
        if !publication_permit_valid(
            same_operation,
            (
                self.expected_agent_revision as u64,
                self.expected_seq as u64,
            ),
            (agent.revision, agent.conversation.last_seq),
            MAX_SEQUENCE as u64,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
    /// Compare the decoded admission against the caller's captured Agent and request.
    // formal: blocked — Compare the BSON fingerprint and pass the exact stored and observed bindings to the verified classifier. | BSON | agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
    pub fn binding(
        &self,
        agent: &Agent,
        incarnation: &str,
        operation: &PublicationIdentity,
    ) -> AdmissionRead {
        classify_admission_read(
            &PublicationBinding {
                agent: &self.agent_id,
                incarnation: &self.incarnation,
                owner: &self.owner,
                key: &self.publication_key,
                appended_at: &self.appended_at,
            },
            &PublicationBinding {
                agent: agent.id.as_str(),
                incarnation,
                owner: agent.owner.as_str(),
                key: &operation.key,
                appended_at: &operation.appended_at,
            },
            self.fingerprint == operation.fingerprint,
        )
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

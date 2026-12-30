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
    agent_log_reader_rules::{AdmissionRead, PublicationBinding},
    agent_log_segments::{corrupt, digest, required_nullable},
};

#[doc(hidden)]
pub mod rules;
pub use rules::{AdmissionKind, GateName, GateProof};
use rules::{DigestKind, Fingerprint, Request, Stored};

fn fingerprint(value: &Binary) -> Fingerprint<'_> {
    use mongodb::bson::spec::BinarySubtype;
    let kind = match value.subtype {
        BinarySubtype::Generic => DigestKind::Generic,
        BinarySubtype::Reserved(code) => DigestKind::Reserved(code),
        BinarySubtype::UserDefined(code) => DigestKind::UserDefined(code),
        other => DigestKind::Driver(other.into()),
    };
    Fingerprint {
        kind,
        bytes: &value.bytes,
    }
}

pub const PENDING_WORKER_PREFIX: &str =
    match std::str::from_utf8(&crate::agent_log_reader_rules::PENDING_WORKER_PREFIX_BYTES) {
        Ok(prefix) => prefix,
        Err(_) => panic!("pending worker namespace must be valid UTF-8"),
    };

impl GateName {
    // formal: no decision — The two unit variants have distinct fixed storage tags.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Segments => "agent_log_segments_v1",
            Self::CapacityRecovery => "agent_log_capacity_recovery_v1",
        }
    }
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
    // formal: core — Check request bounds, the BSON digest shape and the parsed timestamp. | BSON and time parser | Pass the request and parsed timestamp observation. | rules::request_valid
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        let request = Request {
            key: &self.key,
            appended_at: &self.appended_at,
            digest: fingerprint(&self.fingerprint),
        };
        if !rules::request_valid(&request, seconds_from_rfc3339(&self.appended_at).is_some()) {
            return Err(corrupt());
        }
        Ok(())
    }
}

// formal: core — Encode the unchanged decimal byte lengths and verbatim fields. | Rust formatting | Render the exact frame. | rules::identity_frame
pub fn publication_identity(agent: &str, incarnation: &str, key: &str) -> String {
    use std::fmt::Write as _;

    let frame = rules::identity_frame(agent, incarnation, key);
    let mut encoded = String::new();
    for (index, part) in frame.parts.into_iter().enumerate() {
        if index != 0 {
            encoded.push_str(frame.separator);
        }
        match part {
            rules::IdentityPart::ByteLength(size) => write!(&mut encoded, "{size}")
                .expect("formatting a byte length into a String cannot fail"),
            rules::IdentityPart::Text(text) => encoded.push_str(text),
        }
    }
    encoded
}

pub const ADMISSIONS: &str = "agent_log_admissions";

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
    // formal: blocked — Require BSON Int64 fields and the original explicit nullable recovery proof. | BSON decode | agent_log_strand_c::publication_admission_preserves_the_wire_record
    pub fn read(row: Document) -> Result<Self, SandboxStoreError> {
        for field in ["format_version", "expected_agent_revision", "expected_seq"] {
            row.get_i64(field).map_err(|_| corrupt())?;
        }
        let value: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        value.validate()?;
        Ok(value)
    }

    // formal: core — Validate the exact stored admission identity, timestamps, digest and gate evidence. | BSON and time parser | Parse the two timestamps and render the specified identity frame. | rules::receipt_valid
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        let receipt = Stored {
            id: &self.id,
            format: self.format_version,
            agent: &self.agent_id,
            incarnation: &self.incarnation,
            owner: &self.owner,
            revision: self.expected_agent_revision,
            sequence: self.expected_seq,
            kind: self.kind,
            writer: self.writer_gate,
            recovery: self.recovery_gate,
            request: Request {
                key: &self.publication_key,
                appended_at: &self.appended_at,
                digest: fingerprint(&self.fingerprint),
            },
        };
        if !rules::receipt_inputs_fit(&receipt)
            || !rules::receipt_valid(
                &receipt,
                &publication_identity(&self.agent_id, &self.incarnation, &self.publication_key),
                seconds_from_rfc3339(&self.appended_at).is_some(),
                seconds_from_rfc3339(&self.admitted_at).is_some(),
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
    // formal: core — Verify the exact Agent and operation binding before checked revision and sequence bounds. | Agent and BSON | Project the validated admission and observed position. | rules::permits
    pub fn permits(
        &self,
        agent: &Agent,
        operation: &PublicationIdentity,
        kind: AdmissionKind,
    ) -> Result<(), SandboxStoreError> {
        self.validate()?;
        operation.validate()?;
        let binding = self.binding(agent, &digest::incarnation(agent), operation);
        if !rules::permits(
            binding,
            self.kind,
            kind,
            (
                self.expected_agent_revision as u64,
                self.expected_seq as u64,
            ),
            (agent.revision, agent.conversation.last_seq),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
    /// Compare the decoded admission against the caller's captured Agent and request.
    // formal: core — Compare the exact stored and requested identity, fingerprint and timestamp. | BSON | Project both typed fingerprints without comparing them in the wrapper. | rules::binding
    pub fn binding(
        &self,
        agent: &Agent,
        incarnation: &str,
        operation: &PublicationIdentity,
    ) -> AdmissionRead {
        rules::binding(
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
            fingerprint(&self.fingerprint),
            fingerprint(&operation.fingerprint),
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

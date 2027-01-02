//! Durable evidence of admission for one exact Agent log publication.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent},
    seconds_from_rfc3339,
};
use mongodb::{
    bson::{self, Binary, Document},
    ClientSession, Database,
};
use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    agent_log_reader_rules::{AdmissionRead, PublicationBinding},
    agent_log_segments::{corrupt, digest, required_nullable},
    stored_enum::variant_name,
};

#[doc(hidden)]
pub mod rules;
use rules::{counters_signed, DigestKind, Fingerprint, Request, Stored};
pub use rules::{AdmissionKind, GateName, GateProof};

// formal: blocked — Give each BSON binary subtype its own digest kind. | BSON | The driver's subtype list is open, so a later subtype keeps its stored code. | agent_log_encoding::every_subtype_code_keeps_its_kind_and_payload
pub fn fingerprint(value: &Binary) -> Fingerprint<'_> {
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
    // formal: core — Give each gate its own stored name. | agent_log_storage::publication_admission::rules::gate_name
    pub fn as_str(self) -> &'static str {
        rules::gate_name(self)
    }
}

impl Serialize for GateName {
    // formal: core — Write the stored name of the gate. | Serde | Write one text value. | agent_log_storage::publication_admission::rules::gate_name
    fn serialize<S: Serializer>(&self, target: S) -> Result<S::Ok, S::Error> {
        target.serialize_str(rules::gate_name(*self))
    }
}

impl<'de> Deserialize<'de> for GateName {
    // formal: core — Read a gate only from its exact stored name. | Serde | Any other text is a decode error. | agent_log_storage::publication_admission::rules::stored_gate
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        let name = variant_name(source)?;
        rules::stored_gate(&name).ok_or_else(|| D::Error::custom("unknown Agent log gate"))
    }
}

impl Serialize for AdmissionKind {
    // formal: core — Write the stored name of the admission kind. | Serde | Write one text value. | agent_log_storage::publication_admission::rules::admission_kind_name
    fn serialize<S: Serializer>(&self, target: S) -> Result<S::Ok, S::Error> {
        target.serialize_str(rules::admission_kind_name(*self))
    }
}

impl<'de> Deserialize<'de> for AdmissionKind {
    // formal: core — Read an admission kind only from its exact stored name. | Serde | Any other text is a decode error. | agent_log_storage::publication_admission::rules::stored_admission_kind
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        let name = variant_name(source)?;
        rules::stored_admission_kind(&name)
            .ok_or_else(|| D::Error::custom("unknown Agent log admission kind"))
    }
}

/// The stored fields of a gate proof, in their original order.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredGateProof {
    name: GateName,
    revision: i64,
}

impl Serialize for GateProof {
    // formal: blocked — Write both fields of the proof. | Serde | The format writes the fields in their stored order. | agent_log_strand_c::publication_admission_preserves_the_wire_record
    fn serialize<S: Serializer>(&self, target: S) -> Result<S::Ok, S::Error> {
        StoredGateProof {
            name: self.name,
            revision: self.revision,
        }
        .serialize(target)
    }
}

impl<'de> Deserialize<'de> for GateProof {
    // formal: blocked — Read both fields of the proof. | Serde | The format reads the fields and refuses an unknown one. | agent_log_strand_c::publication_admission_preserves_the_wire_record
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        StoredGateProof::deserialize(source)
            .map(|StoredGateProof { name, revision }| Self { name, revision })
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
    // formal: core — Check request bounds, the BSON digest shape and the parsed timestamp. | BSON and time parser | Pass the request and parsed timestamp observation. | agent_log_storage::publication_admission::rules::request_valid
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

// formal: core — Encode the unchanged decimal byte lengths and verbatim fields. | agent_log_storage::publication_admission::rules::identity_frame
pub fn publication_identity(agent: &str, incarnation: &str, key: &str) -> String {
    rules::identity_frame(agent, incarnation, key)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    // formal: core — Name the stored width of the three counters, decode the row and hand it to its validation. | BSON decode | Also decided by retained_log_validation::retained_admission_record. | agent_log_storage::publication_admission::rules::counters_signed
    pub fn read(row: Document) -> Result<Self, SandboxStoreError> {
        let signed = |field| matches!(row.get(field), Some(bson::Bson::Int64(_)));
        if !counters_signed(
            signed("format_version"),
            signed("expected_agent_revision"),
            signed("expected_seq"),
        ) {
            return Err(corrupt());
        }
        let value: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        value.validate()?;
        Ok(value)
    }

    // formal: core — Validate the exact stored admission identity, timestamps, digest and gate evidence. | BSON and time parser | Parse the two timestamps and pass the original row fields. | retained_log_validation::retained_admission_record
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
        if !crate::retained_log_validation::retained_admission_record(
            &receipt,
            &self.admitted_at,
            |appended_at, admitted_at| {
                (
                    seconds_from_rfc3339(appended_at).is_some(),
                    seconds_from_rfc3339(admitted_at).is_some(),
                )
            },
        ) {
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
    // formal: core — Verify the exact Agent and operation binding before checked revision and sequence bounds. | Agent and BSON | Project the validated admission and observed position. | agent_log_storage::publication_admission::rules::permits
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
    // formal: core — Compare the exact stored and requested identity, fingerprint and timestamp. | BSON | Project both typed fingerprints without comparing them in the wrapper. | agent_log_storage::publication_admission::rules::binding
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
// formal: blocked — Insert the supplied row in the caller's transaction. | MongoDB driver | The unique key of the server refuses a second row. | agent_log_encoding::driver_writes_return_the_drivers_own_error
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

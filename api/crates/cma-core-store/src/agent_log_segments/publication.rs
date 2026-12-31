//! Immutable completion evidence, distinct from admission and current head.
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent},
    seconds_from_rfc3339,
};
use mongodb::bson::{self, Binary, Document};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{corrupt, digest, Head, MAX_SEQUENCE};

pub use crate::agent_log_storage::publication_admission::{
    publication_identity as identity, PublicationIdentity,
};

pub mod rules;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    #[serde(rename = "_id")]
    pub id: String,
    pub format_version: i64,
    pub agent_id: String,
    pub incarnation: String,
    pub publication_key: String,
    pub fingerprint: Binary,
    pub appended_at: String,
    pub expected_revision: i64,
    pub expected_seq: i64,
    pub first_seq: i64,
    pub last_seq: i64,
    pub result_revision: i64,
    pub head_revision: i64,
    pub active_ordinal: i64,
    #[serde(deserialize_with = "super::required_nullable")]
    pub previous_seal: Option<Binary>,
    pub result_digest: Binary,
    /// Format 2 binds the full Agent independently of the caller's domain result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_digest: Option<Binary>,
}

// formal: core — Hash the canonical JSON from the original value with the exact publication frame. | Serde and SHA-256 | Sort the object keys, then hash the domain of this digest and the framed bytes. | agent_log_segments::publication::rules::digest_domain
fn canonical_digest<T: Serialize>(
    domain: rules::DigestDomain,
    value: &T,
) -> Result<Binary, SandboxStoreError> {
    let mut canonical = serde_json::to_value(value).map_err(|_| corrupt())?;
    canonical.sort_all_objects();
    let bytes = serde_json::to_vec(&canonical).map_err(|_| corrupt())?;
    let mut hash = Sha256::new();
    hash.update(rules::digest_domain(domain));
    digest::field(&mut hash, &bytes);
    let output = hash.finalize();
    Ok(digest::binary(output.to_vec()))
}

// formal: core — Retain the original result digest frame. | Serde and SHA-256 | Select the result domain for the canonical digest. | agent_log_segments::publication::rules::digest_domain
pub fn result_digest<T: Serialize>(result: &T) -> Result<Binary, SandboxStoreError> {
    canonical_digest(rules::DigestDomain::Result, result)
}

// formal: core — Retain the original request digest frame. | Serde and SHA-256 | Select the request domain for the canonical digest. | agent_log_segments::publication::rules::digest_domain
pub fn request_digest<T: Serialize>(request: &T) -> Result<Binary, SandboxStoreError> {
    canonical_digest(rules::DigestDomain::Request, request)
}

/// Separate from the immutable, caller-specific domain result witness.
// formal: core — Retain the independent Agent digest frame. | Serde and SHA-256 | Select the Agent domain for the canonical digest. | agent_log_segments::publication::rules::digest_domain
pub fn agent_digest(agent: &Agent) -> Result<Binary, SandboxStoreError> {
    canonical_digest(rules::DigestDomain::Agent, agent)
}

// formal: core — Bind both Agents to the Head of the same creation. | Agent incarnation digest | Report another identity or position as corrupt. | agent_log_segments::publication::rules::build_binding
fn check_build(current: &Agent, next: &Agent, head: &Head) -> Result<(), SandboxStoreError> {
    if !rules::build_binding(
        (current.id.as_str(), &digest::incarnation(current)),
        (
            next.id.as_str(),
            &digest::incarnation(next),
            next.conversation.last_seq,
        ),
        (&head.agent_id, &head.incarnation, head.last_seq),
    ) {
        return Err(corrupt());
    }
    Ok(())
}

impl Publication {
    // formal: core — Build a receipt with the exact positions of the original Agents. | BSON, digest and Layer 2 Agent | Bind both Agents to the Head first and validate the finished record. Both checks name their own rules. | agent_log_segments::publication::rules::build_positions
    pub fn new(
        current: &Agent,
        next: &Agent,
        head: &Head,
        operation: &PublicationIdentity,
        result_digest: Binary,
    ) -> Result<Self, SandboxStoreError> {
        operation.validate()?;
        head.validate()?;
        check_build(current, next, head)?;
        let positions = rules::build_positions(
            current.revision,
            current.conversation.last_seq,
            next.revision,
        )
        .ok_or_else(corrupt)?;
        let value = Self {
            id: identity(current.id.as_str(), &head.incarnation, &operation.key),
            format_version: 2,
            agent_id: current.id.0.clone(),
            incarnation: head.incarnation.clone(),
            publication_key: operation.key.clone(),
            fingerprint: operation.fingerprint.clone(),
            appended_at: operation.appended_at.clone(),
            expected_revision: positions.expected_revision,
            expected_seq: positions.expected_sequence,
            first_seq: positions.first_sequence,
            last_seq: head.last_seq,
            result_revision: positions.result_revision,
            head_revision: head.revision,
            active_ordinal: head.active_ordinal,
            previous_seal: head.previous_seal.clone(),
            result_digest,
            agent_digest: Some(agent_digest(next)?),
        };
        value.validate()?;
        Ok(value)
    }

    // formal: core — Preserve the original BSON version and ordered required integer fields. | BSON and Serde | Check the version with its Agent witness and the Int64 fields, then decode and validate the record. | agent_log_segments::publication::rules::wire_version
    pub fn read(row: Document) -> Result<Self, SandboxStoreError> {
        // Historical v1 never carried an Agent witness, including explicit null.
        if !rules::wire_version(
            row.get_i64("format_version").ok(),
            row.contains_key("agent_digest"),
        ) {
            return Err(corrupt());
        }
        for field in [
            "format_version",
            "expected_revision",
            "expected_seq",
            "first_seq",
            "last_seq",
            "result_revision",
            "head_revision",
            "active_ordinal",
        ] {
            row.get_i64(field).map_err(|_| corrupt())?;
        }
        let value: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        value.validate()?;
        Ok(value)
    }

    // formal: core — Pair the record format with its Agent witness. | Stored record | Read the format and the presence of the witness. | agent_log_segments::publication::rules::record_version
    fn version_matches(&self) -> bool {
        rules::record_version(self.format_version, self.agent_digest.is_some())
    }

    // formal: core — Require the incarnation as a lowercase digest. | Stored record | Read its original bytes. | rules::lower_hex_64
    fn incarnation_is_digest(&self) -> bool {
        crate::rules::lower_hex_64(self.incarnation.as_bytes())
    }

    // formal: core — Bound the Agent, key and time texts. | Stored record | Read their original bytes. | agent_log_segments::publication::rules::record_text_bytes
    fn text_fits(&self) -> bool {
        rules::record_text_bytes(
            self.agent_id.as_bytes(),
            self.publication_key.as_bytes(),
            self.appended_at.as_bytes(),
        )
    }

    // formal: core — Require the stored ID that this Agent, incarnation and key produce. | Identity framing | Frame the identity again and compare it. | rules::retained_text
    fn identity_matches(&self) -> bool {
        crate::rules::retained_text(
            Some(&self.id),
            &identity(&self.agent_id, &self.incarnation, &self.publication_key),
        )
        .is_ok()
    }

    // formal: core — Require the exact retained source ranges beside the other parts of the record. | BSON, identity framing and time parser | Check version, digests, identity, text sizes and time. Each of these parts names its own rule. | agent_log_segments::publication::rules::record_coordinates
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !self.version_matches()
            || self
                .agent_digest
                .as_ref()
                .is_some_and(|value| !digest::valid_digest(value))
            || !self.incarnation_is_digest()
            || !self.text_fits()
            || !self.identity_matches()
            || !digest::valid_digest(&self.fingerprint)
            || !digest::valid_digest(&self.result_digest)
            || seconds_from_rfc3339(&self.appended_at).is_none()
            || !rules::record_coordinates(
                rules::Coordinates {
                    expected_revision: self.expected_revision,
                    result_revision: self.result_revision,
                    expected_sequence: self.expected_seq,
                    first: self.first_seq,
                    last: self.last_seq,
                    head_revision: self.head_revision,
                    active_ordinal: self.active_ordinal,
                    predecessor_present: self.previous_seal.is_some(),
                },
                MAX_SEQUENCE,
            )
            || self
                .previous_seal
                .as_ref()
                .is_some_and(|seal| !digest::valid_digest(seal))
        {
            return Err(corrupt());
        }
        Ok(())
    }

    // formal: core — Qualify both inputs and compare the exact retained request. | BSON and Agent incarnation digest | Validate the record and the request, then compare every original field. | agent_log_segments::publication::rules::request_matches
    pub fn matches_request(
        &self,
        agent: &Agent,
        operation: &PublicationIdentity,
    ) -> Result<(), SandboxStoreError> {
        self.validate()?;
        operation.validate()?;
        if !rules::request_matches(
            rules::Request {
                agent: &self.agent_id,
                incarnation: &self.incarnation,
                key: &self.publication_key,
                fingerprint: &self.fingerprint.bytes,
                appended_at: &self.appended_at,
            },
            rules::Request {
                agent: agent.id.as_str(),
                incarnation: &digest::incarnation(agent),
                key: &operation.key,
                fingerprint: &operation.fingerprint.bytes,
                appended_at: &operation.appended_at,
            },
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "writer_receipt_tests.rs"]
mod tests;

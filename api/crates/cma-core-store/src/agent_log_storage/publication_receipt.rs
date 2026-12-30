//! Immutable completion evidence, distinct from admission and current head.
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent},
    seconds_from_rfc3339,
};
use mongodb::bson::{self, Binary, Document};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    agent_log_reader_rules::{
        publication_first_sequence, publication_head_valid, publication_incarnation_valid,
        publication_request_fits, publication_request_matches, publication_source_matches,
        publication_window_valid, publication_witness_field_valid, publication_witness_valid,
    },
    agent_log_segments::{corrupt, digest, required_nullable, Head, MAX_SEQUENCE},
};

use super::publication_admission::{publication_identity as identity, PublicationIdentity};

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
    #[serde(deserialize_with = "required_nullable")]
    pub previous_seal: Option<Binary>,
    pub result_digest: Binary,
    /// Format 2 binds the full Agent independently of the caller's domain result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_digest: Option<Binary>,
}

// formal: blocked — Serialize canonical JSON with the original domain tag and byte prefix. | Serde and SHA-256 | canonical_request_and_result_digests_preserve_values_and_separate_domains
fn canonical_digest<T: Serialize>(domain: &[u8], value: &T) -> Result<Binary, SandboxStoreError> {
    let mut canonical = serde_json::to_value(value).map_err(|_| corrupt())?;
    canonical.sort_all_objects();
    let bytes = serde_json::to_vec(&canonical).map_err(|_| corrupt())?;
    let mut hash = Sha256::new();
    hash.update(domain);
    digest::field(&mut hash, &bytes);
    Ok(digest::binary(hash.finalize().to_vec()))
}

// formal: blocked — Domain-separate the retained caller result. | SHA-256 | canonical_request_and_result_digests_preserve_values_and_separate_domains
pub fn result_digest<T: Serialize>(result: &T) -> Result<Binary, SandboxStoreError> {
    canonical_digest(b"cma.agent-log.publication-result.v1\0", result)
}

// formal: blocked — Domain-separate the retained request payload. | SHA-256 | canonical_request_and_result_digests_preserve_values_and_separate_domains
pub fn request_digest<T: Serialize>(request: &T) -> Result<Binary, SandboxStoreError> {
    canonical_digest(b"cma.agent-log.publication-request.v1\0", request)
}

/// Separate from the immutable, caller-specific domain result witness.
// formal: blocked — Bind the full retained Agent using the existing canonical digest. | SHA-256 | current_publication_uses_unique_head_lookup_and_refuses_index_drift_or_ambiguity
pub fn agent_digest(agent: &Agent) -> Result<Binary, SandboxStoreError> {
    canonical_digest(b"cma.agent-log.current-agent.v1\0", agent)
}

impl Publication {
    // formal: blocked — Capture exact Agent and head fields with the original witness digest and verified source and sequence constraints. | Agent and BSON | original_caller_receipt_accepts_commit_and_refuses_foreign_or_aborted_attempt
    pub fn new(
        current: &Agent,
        next: &Agent,
        head: &Head,
        operation: &PublicationIdentity,
        result_digest: Binary,
    ) -> Result<Self, SandboxStoreError> {
        operation.validate()?;
        head.validate()?;
        if !publication_source_matches(
            (current.id.as_str(), &digest::incarnation(current)),
            (next.id.as_str(), &digest::incarnation(next)),
            (&head.agent_id, &head.incarnation, head.last_seq),
            next.conversation.last_seq,
        ) {
            return Err(corrupt());
        }
        let value = Self {
            id: identity(current.id.as_str(), &head.incarnation, &operation.key),
            format_version: 2,
            agent_id: current.id.0.clone(),
            incarnation: head.incarnation.clone(),
            publication_key: operation.key.clone(),
            fingerprint: operation.fingerprint.clone(),
            appended_at: operation.appended_at.clone(),
            expected_revision: i64::try_from(current.revision).map_err(|_| corrupt())?,
            expected_seq: i64::try_from(current.conversation.last_seq).map_err(|_| corrupt())?,
            first_seq: publication_first_sequence(
                i64::try_from(current.conversation.last_seq).map_err(|_| corrupt())?,
            )
            .ok_or_else(corrupt)?,
            last_seq: head.last_seq,
            result_revision: i64::try_from(next.revision).map_err(|_| corrupt())?,
            head_revision: head.revision,
            active_ordinal: head.active_ordinal,
            previous_seal: head.previous_seal.clone(),
            result_digest,
            agent_digest: Some(agent_digest(next)?),
        };
        value.validate()?;
        Ok(value)
    }

    // formal: blocked — Decode Int64 fields and enforce the original presence rule for the legacy witness. | BSON | agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
    pub fn read(row: Document) -> Result<Self, SandboxStoreError> {
        // Historical v1 never carried an Agent witness, including explicit null.
        if !publication_witness_field_valid(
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

    // formal: blocked — Decode the BSON and timestamp evidence for the verified receipt constraints. | BSON and timestamp parsing | agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !publication_witness_valid(
            self.format_version,
            self.agent_digest.as_ref().map(digest::valid_digest),
        ) || self.agent_id.is_empty()
            || self.agent_id.len() > 512
            || !publication_incarnation_valid(&self.incarnation)
            || !publication_request_fits(self.publication_key.len(), self.appended_at.len())
            || self.id != identity(&self.agent_id, &self.incarnation, &self.publication_key)
            || !digest::valid_digest(&self.fingerprint)
            || !digest::valid_digest(&self.result_digest)
            || seconds_from_rfc3339(&self.appended_at).is_none()
            || !publication_window_valid(
                (self.expected_revision, self.result_revision),
                (self.expected_seq, self.first_seq, self.last_seq),
                MAX_SEQUENCE,
            )
            || !publication_head_valid(
                self.head_revision,
                self.active_ordinal,
                self.previous_seal.as_ref().map(digest::valid_digest),
            )
        {
            return Err(corrupt());
        }
        Ok(())
    }

    // formal: blocked — Observe the exact Agent identity and BSON request fingerprint before matching the stored request. | Agent and BSON | original_caller_receipt_accepts_commit_and_refuses_foreign_or_aborted_attempt
    pub fn matches_request(
        &self,
        agent: &Agent,
        operation: &PublicationIdentity,
    ) -> Result<(), SandboxStoreError> {
        self.validate()?;
        operation.validate()?;
        if !publication_request_matches(
            (
                &self.agent_id,
                &self.incarnation,
                &self.publication_key,
                &self.appended_at,
            ),
            (
                agent.id.as_str(),
                &digest::incarnation(agent),
                &operation.key,
                &operation.appended_at,
            ),
            self.fingerprint == operation.fingerprint,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "publication_receipt_tests.rs"]
mod tests;

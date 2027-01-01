//! Durable idempotency claims shared by side-effecting public operations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("operation_spec.rs");
use std::time::{Duration, SystemTime};

use crate::SubjectId;

/// Shared public operation-key grammar: one to 255 visible ASCII bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == visible_key(bytes)))]
pub fn valid_idempotency_key(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= 255
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures visible_byte(*byte, r)))]
            |byte| (0x21..=0x7e).contains(byte),
        )
}

/// Failure returned by a durable foundation store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum StoreError {
    /// The store could not be reached.
    #[cfg_attr(not(verus_keep_ghost), error("store unavailable: {0}"))]
    Unavailable(String),
    /// Durable bytes did not satisfy their contract.
    #[cfg_attr(not(verus_keep_ghost), error("stored data not usable: {0}"))]
    Malformed(String),
    /// A requested reference cannot be used by this mutation.
    #[cfg_attr(not(verus_keep_ghost), error("requested reference unavailable: {0}"))]
    ReferenceUnavailable(String),
    /// Another writer changed the record after it was read.
    #[cfg_attr(
        not(verus_keep_ghost),
        error("stored revision changed: expected {expected}, found {actual}")
    )]
    RevisionConflict { expected: u64, actual: u64 },
}

/// One subject-scoped attempt to perform a named operation once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationClaim {
    claim_id: String,
    subject: SubjectId,
    operation: String,
    key: String,
    fingerprint: [u8; 32],
    lease_expires_at: SystemTime,
    outcome_retention: Duration,
}

impl OperationClaim {
    /// Build a durable operation claim.
    // formal: core — Bind subject, operation, key, fingerprint and lifetimes to a fresh UUID claim. | ids::generated_identifier_text
    pub fn new(
        subject: SubjectId,
        operation: impl Into<String>,
        key: impl Into<String>,
        fingerprint: [u8; 32],
        lease_expires_at: SystemTime,
        outcome_retention: Duration,
    ) -> Self {
        let mut buffer = uuid::Uuid::encode_buffer();
        let id = uuid::Uuid::new_v4();
        // UUID 1.28 Simple::encode_lower preserves the unprefixed simple Display form.
        let claim_text = id.simple().encode_lower(&mut buffer);
        Self {
            claim_id: crate::ids::generated_identifier_text("", claim_text),
            subject,
            operation: operation.into(),
            key: key.into(),
            fingerprint,
            lease_expires_at,
            outcome_retention,
        }
    }

    /// Unique generation owned only by the process that acquired this claim.
    // formal: core — Borrow the unique claim generation. | ids::borrow_identifier_text
    pub fn claim_id(&self) -> &str {
        crate::ids::borrow_identifier_text(&self.claim_id)
    }

    /// The subject whose operation this is.
    // formal: no decision — Borrow the original subject.
    pub fn subject(&self) -> &SubjectId {
        &self.subject
    }

    /// The interface-defined operation name.
    // formal: core — Borrow the interface operation name. | ids::borrow_identifier_text
    pub fn operation(&self) -> &str {
        crate::ids::borrow_identifier_text(&self.operation)
    }

    /// The caller-supplied operation key.
    // formal: core — Borrow the supplied operation key. | ids::borrow_identifier_text
    pub fn key(&self) -> &str {
        crate::ids::borrow_identifier_text(&self.key)
    }

    /// A digest of everything that distinguishes the request.
    // formal: no decision — Borrow all 32 request fingerprint bytes.
    pub fn fingerprint(&self) -> &[u8; 32] {
        &self.fingerprint
    }

    /// The finite ownership window for the process executing this claim.
    // formal: no decision — Return the exact lease deadline.
    pub fn lease_expires_at(&self) -> SystemTime {
        self.lease_expires_at
    }

    /// How long an exact completed outcome remains replayable.
    // formal: no decision — Return the supplied replay duration.
    pub fn outcome_retention(&self) -> Duration {
        self.outcome_retention
    }
}

/// What an atomic attempt to reserve an operation key found.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperationReservation {
    Acquired,
    Pending,
    RecoveryRequired,
    Complete(Vec<u8>),
    FingerprintMismatch,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_keys_share_the_public_visible_ascii_contract() {
        for (key, accepted) in [
            (b"retry-1".to_vec(), true),
            (b"".to_vec(), false),
            (b"contains space".to_vec(), false),
            (b"line\nfeed".to_vec(), false),
            (b"\xff".to_vec(), false),
            (vec![b'x'; 255], true),
            (vec![b'x'; 256], false),
        ] {
            assert_eq!(valid_idempotency_key(&key), accepted);
        }
    }

    #[test]
    fn a_claim_preserves_its_durable_identity() {
        let deadline = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let claim = OperationClaim::new(
            SubjectId::new("subject-a"),
            "create-resource",
            "attempt-a",
            [9; 32],
            deadline,
            Duration::from_secs(86_400),
        );
        assert_eq!(claim.subject().as_str(), "subject-a");
        assert_eq!(claim.operation(), "create-resource");
        assert_eq!(claim.key(), "attempt-a");
        assert_eq!(claim.fingerprint(), &[9; 32]);
        assert!(!claim.claim_id().is_empty());
        assert_eq!(claim.lease_expires_at(), deadline);
    }
}

//! Which old row answers a creation request, and what an exact row proves.

use super::super::creation_evidence::{legacy_receipt_bytes, valid_sandbox_id, RetainedReceipt};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The length of a stored claim or operation ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ID_LENGTH: usize = 32;
/// The length of a SHA-256 fingerprint in bytes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FINGERPRINT_BYTES: usize = 32;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyOperation {
    Sandbox,
    AgentBootstrap,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireAlgorithm {
    Nyxid,
    Sha256,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacySource {
    Claim,
    Lifecycle,
    NotCovered,
}

/// Why the old rows prove nothing about the request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyGap {
    NoDurableEvidence,
    FingerprintUnavailable,
    GenerationAmbiguous,
    RecoveryRequired,
    CoverageUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredClaim<'a> {
    Absent,
    Text(&'a str),
    Other,
}

/// The checked fields of a stored claim. A field of another type is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimFacts<'a> {
    pub claim: StoredClaim<'a>,
    pub fingerprint: Option<&'a [u8]>,
    pub oversize: Option<bool>,
    pub receipt: RetainedReceipt<'a>,
    pub live: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimAnswer<'a> {
    Gap(LegacyGap),
    Unreadable,
    Conflict,
    InProgress,
    Receipt(&'a str, &'a [u8]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityAnswer {
    Exact,
    Unreadable,
    Conflict,
}

/// Rule — A Sandbox creation is looked up in the old claims only while their custody is on. An Agent bootstrap always has its operation.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures legacy_source_rule(operation, custody, source)))]
pub fn legacy_source(operation: LegacyOperation, custody: bool) -> LegacySource {
    match operation {
        LegacyOperation::Sandbox if custody => LegacySource::Claim,
        LegacyOperation::Sandbox => LegacySource::NotCovered,
        LegacyOperation::AgentBootstrap => LegacySource::Lifecycle,
    }
}

/// Rule — A row counts only with exactly the current schema version.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures current_row_rule(stored, version, current)))]
pub fn current_row(stored: Option<i64>, version: i64) -> bool {
    match stored {
        Some(stored) => stored == version,
        None => false,
    }
}

/// Rule — A stored ID has exactly 32 lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures legacy_id_rule(id, valid)))]
pub fn legacy_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != ID_LENGTH {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == 32, bytes@ == id.spec_bytes(), index <= 32,
            forall|i: int| 0 <= i < index ==> lower_hex_byte(#[trigger] bytes@[i]),
        decreases 32 - index,
    ))]
    while index < ID_LENGTH {
        if !matches!(bytes[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — A number below sixteen has its lowercase hexadecimal digit. A larger number has none.
#[cfg_attr(verus_keep_ghost, verus_spec(digit => ensures hex_digit_rule(value, digit)))]
pub fn hex_digit(value: u8) -> u8 {
    match value {
        0..=9 => b'0' + value,
        10..=15 => b'a' + (value - 10),
        _ => 0,
    }
}

/// Rule — A fingerprint matches only the digest that spells out all of its 32 bytes in lowercase hexadecimal.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures fingerprint_matches_rule(stored, digest, matches)))]
pub fn fingerprint_matches(stored: &[u8], digest: &str) -> bool {
    let text = digest.as_bytes();
    if stored.len() != FINGERPRINT_BYTES || text.len() != 2 * FINGERPRINT_BYTES {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant stored.len() == 32, text.len() == 64, text@ == digest.spec_bytes(), index <= 32,
            forall|i: int| 0 <= i < index ==> #[trigger] byte_spelled(stored@, text@, i),
        decreases 32 - index,
    ))]
    while index < FINGERPRINT_BYTES {
        let byte = stored[index];
        let spelled =
            text[2 * index] == hex_digit(byte / 16) && text[2 * index + 1] == hex_digit(byte % 16);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(spelled == byte_spelled(stored@, text@, index as int)); }
        if !spelled {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — The checks run in this order: request digest, asked claim, stored claim, fingerprint, size, response, lease. The first one that fails gives the answer, and only an exact claim returns its response.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures claim_answer_rule(algorithm, asked, digest, row, answer)))]
pub fn claim_answer<'a>(
    algorithm: WireAlgorithm,
    asked: Option<&str>,
    digest: &str,
    row: ClaimFacts<'a>,
) -> ClaimAnswer<'a> {
    match algorithm {
        WireAlgorithm::Sha256 => {}
        WireAlgorithm::Nyxid => return ClaimAnswer::Gap(LegacyGap::FingerprintUnavailable),
    }
    let claim = match (asked, row.claim) {
        (None, _) | (Some(_), StoredClaim::Absent) => {
            return ClaimAnswer::Gap(LegacyGap::GenerationAmbiguous)
        }
        (Some(_), StoredClaim::Other) => return ClaimAnswer::Unreadable,
        (Some(asked), StoredClaim::Text(claim)) => {
            if !legacy_id(claim) {
                return ClaimAnswer::Unreadable;
            }
            if asked != claim {
                return ClaimAnswer::Conflict;
            }
            claim
        }
    };
    match row.fingerprint {
        Some(stored) if stored.len() == FINGERPRINT_BYTES => {
            if !fingerprint_matches(stored, digest) {
                return ClaimAnswer::Conflict;
            }
        }
        _ => return ClaimAnswer::Unreadable,
    }
    match row.oversize {
        None => return ClaimAnswer::Unreadable,
        Some(true) => return ClaimAnswer::Gap(LegacyGap::RecoveryRequired),
        Some(false) => {}
    }
    match (legacy_receipt_bytes(row.receipt), row.live) {
        (None, _) | (Some(None), None) => ClaimAnswer::Unreadable,
        (Some(Some(bytes)), _) => ClaimAnswer::Receipt(claim, bytes),
        (Some(None), Some(true)) => ClaimAnswer::InProgress,
        (Some(None), Some(false)) => ClaimAnswer::Gap(LegacyGap::RecoveryRequired),
    }
}

/// Rule — Only a stored response with status 201 proves a creation.
#[cfg_attr(verus_keep_ghost, verus_spec(created => ensures receipt_created_rule(status, created)))]
pub fn receipt_created(status: u16) -> bool {
    status == 201
}

/// Rule — The created Sandbox has a valid ID and exactly the owner that asks.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures created_sandbox_exact_rule(id, created_owner, owner, exact)))]
pub fn created_sandbox_exact(id: &str, created_owner: &str, owner: &str) -> bool {
    valid_sandbox_id(id) && created_owner == owner
}

/// Rule — The stored operation must have a valid ID, and it must be the asked one when the request names one.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures lifecycle_identity_rule(stored, asked, answer)))]
pub fn lifecycle_identity(stored: &str, asked: Option<&str>) -> IdentityAnswer {
    if !legacy_id(stored) {
        return IdentityAnswer::Unreadable;
    }
    match asked {
        Some(asked) if asked != stored => IdentityAnswer::Conflict,
        _ => IdentityAnswer::Exact,
    }
}

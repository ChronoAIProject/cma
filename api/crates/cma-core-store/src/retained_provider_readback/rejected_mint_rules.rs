//! Which refused mint is kept until its key is revoked, and what follows each try to keep it.

use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::revive_issuance_rules::IssuedCredentialSource;
use crate::agent_log_segments::publication::rules::same_fingerprint;

#[cfg(verus_keep_ghost)]
include!("rejected_mint_rules_spec.rs");

/// The recorded state of a credential issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LateMintState {
    Unknown,
    Accepted,
}

/// A requested issuance beside the credential that its mint returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct MintedCredential<'a> {
    /// Whether the issuance recorded its request before the mint.
    pub prepared: bool,
    pub state: LateMintState,
    /// Each pair names the issuance first and the credential second.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub generations: (u64, u64),
    pub source: IssuedCredentialSource<'a>,
    pub key_valid: bool,
}

// Rule — A refused credential belongs to an unresolved, recorded request of the same Sandbox, owner and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures rejected_mint_bound_rule(mint, bound)))]
pub fn rejected_mint_bound(mint: MintedCredential<'_>) -> bool {
    mint.prepared
        && matches!(mint.state, LateMintState::Unknown)
        && mint.sandboxes.0 == mint.sandboxes.1
        && mint.owners.0 == mint.owners.1
        && mint.generations.0 == mint.generations.1
        && matches!(
            mint.source,
            IssuedCredentialSource::Managed | IssuedCredentialSource::ManagedConnection { .. }
        )
        && mint.key_valid
}

// Rule — An issuance keeps one late key. A stored value that is no text or another key keeps its place.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures late_key_free_rule(present, stored, key, free)))]
pub fn late_key_free(present: bool, stored: Option<&str>, key: &str) -> bool {
    let same = match stored {
        Some(stored) => stored == key,
        None => false,
    };
    !present || same
}

/// The retirement authorization originally recorded with an issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct IssuedGrant<'a> {
    pub grant: &'a [u8],
    pub scope: &'a [u8],
    pub granted_at_ms: u64,
    pub token_generation: Option<u64>,
}

/// The stable fields of a stored issuance. Its next check is reschedulable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct IssuanceCustody<'a> {
    pub operation: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub generation: u64,
    /// Provider identity and request digest in a prepared issuance.
    pub request: Option<(&'a str, &'a str)>,
    pub authority: Option<IssuedGrant<'a>>,
    pub holder: &'a str,
    pub fence: u64,
    pub created_at: &'a str,
    pub state: LateMintState,
}

// Rule — A rejected credential can refer to the same issuance only when every stable field, including every field of its original retirement grant, is equal.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures rejected_issuance_matches_rule(actual, expected, same)
))]
pub fn rejected_issuance_matches(
    actual: IssuanceCustody<'_>,
    expected: IssuanceCustody<'_>,
) -> bool {
    let request = match (actual.request, expected.request) {
        (None, None) => true,
        (Some((provider, digest)), Some((other_provider, other_digest))) => {
            provider == other_provider && digest == other_digest
        }
        _ => false,
    };
    let authority = match (actual.authority, expected.authority) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            same_fingerprint(left.grant, right.grant)
                && same_fingerprint(left.scope, right.scope)
                && left.granted_at_ms == right.granted_at_ms
                && match (left.token_generation, right.token_generation) {
                    (None, None) => true,
                    (Some(left), Some(right)) => left == right,
                    _ => false,
                }
        }
        _ => false,
    };
    actual.operation == expected.operation
        && actual.sandbox == expected.sandbox
        && actual.owner == expected.owner
        && actual.generation == expected.generation
        && request
        && authority
        && actual.holder == expected.holder
        && actual.fence == expected.fence
        && actual.created_at == expected.created_at
        && matches!(
            (actual.state, expected.state),
            (LateMintState::Unknown, LateMintState::Unknown)
                | (LateMintState::Accepted, LateMintState::Accepted)
        )
}

/// Whether the key of a refused mint may still be revoked.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintCustody {
    /// Read whether the credential of this generation was stored.
    ReadCredential,
    Unaccepted,
    /// The issuance moved on or its credential is in use.
    Taken,
}

// Rule — A key may be revoked only while its own issuance stands and no credential of that generation is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures rejected_mint_custody_rule(same, stored, custody)))]
pub fn rejected_mint_custody(same: bool, stored: Option<bool>) -> MintCustody {
    if !same {
        return MintCustody::Taken;
    }
    match stored {
        None => MintCustody::ReadCredential,
        Some(false) => MintCustody::Unaccepted,
        Some(true) => MintCustody::Taken,
    }
}

// Rule — A transient late-key attempt may retry at the next numbered delay only while the transaction budget has another attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures late_key_retry_rule(completed_before, limit, next)
))]
pub fn late_key_retry(completed_before: usize, limit: usize) -> Option<usize> {
    match completed_before.checked_add(1) {
        Some(next) if next < limit => Some(next),
        _ => None,
    }
}

// Rule — A failed handoff keeps its original refusal unless a fresh snapshot proves that the key is still unaccepted.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures late_key_fallback_rule(unaccepted, handoff_error, outcome)
))]
pub fn late_key_fallback<E>(unaccepted: bool, handoff_error: E) -> Result<E, E> {
    if unaccepted {
        Ok(handoff_error)
    } else {
        Err(handoff_error)
    }
}

/// What follows a write of the late key and a possible queue response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LateKeyStage {
    Refuse,
    Queue,
    Staged,
}

// Rule — Only one write permits a queue call, and only a confirmed queue response stages the handoff.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures late_key_stage_rule(matched, queued, next)
))]
pub fn late_key_stage(matched: u64, queued: Option<bool>) -> LateKeyStage {
    if matched != 1 {
        return LateKeyStage::Refuse;
    }
    match queued {
        None => LateKeyStage::Queue,
        Some(true) => LateKeyStage::Staged,
        Some(false) => LateKeyStage::Refuse,
    }
}

/// How one try to keep a key ended: `P` finds the issuance again, `E` is a refusal and `X` a
/// driver error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LateKeyEnd<P, E, X> {
    /// The Sandbox does not retire, so no queue takes the key.
    NoQueue,
    Refused(E),
    /// The driver failed before the commit.
    Driver {
        transient: bool,
        error: X,
    },
    /// The commit was sent.
    Sent {
        outcome: CommitResolution<X>,
        issuance: P,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LateKeyNext<P, E, X> {
    Settled,
    Again(X),
    Refused(E),
    /// Read whether the issuance holds the key. Never write it again.
    Read {
        error: X,
        issuance: P,
    },
    Unavailable(X),
}

// Rule — Only a try that surely wrote nothing starts again. An unknown commit is read and never written again.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures late_key_next_rule(end, next)))]
pub fn late_key_next<P, E, X>(end: LateKeyEnd<P, E, X>) -> LateKeyNext<P, E, X> {
    match end {
        LateKeyEnd::NoQueue => LateKeyNext::Settled,
        LateKeyEnd::Refused(error) => LateKeyNext::Refused(error),
        LateKeyEnd::Driver { transient, error } => {
            if transient {
                LateKeyNext::Again(error)
            } else {
                LateKeyNext::Unavailable(error)
            }
        }
        LateKeyEnd::Sent { outcome, issuance } => match outcome {
            CommitResolution::Committed => LateKeyNext::Settled,
            CommitResolution::Retry(error) => LateKeyNext::Again(error),
            CommitResolution::Unknown(error) => LateKeyNext::Read { error, issuance },
            CommitResolution::Failed(error) => LateKeyNext::Unavailable(error),
        },
    }
}

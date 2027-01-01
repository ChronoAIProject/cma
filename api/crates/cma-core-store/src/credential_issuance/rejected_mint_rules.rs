//! Which refused mint is kept until its key is revoked, and what follows each try to keep it.

use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::IssuanceState;

#[cfg(verus_keep_ghost)]
include!("rejected_mint_rules_spec.rs");

/// A requested issuance beside the credential that its mint returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct MintedCredential<'a> {
    /// Whether the issuance recorded its request before the mint.
    pub prepared: bool,
    pub state: IssuanceState,
    /// Each pair names the issuance first and the credential second.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub generations: (u64, u64),
    pub managed: bool,
    pub key_valid: bool,
}

// Rule — A refused credential belongs to an unresolved, recorded request of the same Sandbox, owner and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures rejected_mint_bound_rule(mint, bound)))]
pub fn rejected_mint_bound(mint: MintedCredential<'_>) -> bool {
    mint.prepared
        && matches!(mint.state, IssuanceState::Unknown)
        && mint.sandboxes.0 == mint.sandboxes.1
        && mint.owners.0 == mint.owners.1
        && mint.generations.0 == mint.generations.1
        && mint.managed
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

// Rule — The late key must be written on exactly one issuance.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures late_key_recorded_rule(matched, recorded)))]
pub fn late_key_recorded(matched: u64) -> bool {
    matched == 1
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

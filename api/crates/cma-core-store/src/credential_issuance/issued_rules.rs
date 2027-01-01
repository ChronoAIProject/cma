//! Which credential an operation has issued, as its stored issuance and its stored key show it.

use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::{
    admission_rules::{operation_issues, IssuingOperation},
    IssuanceIdentity, IssuanceState,
};

#[cfg(verus_keep_ghost)]
include!("issued_rules_spec.rs");

/// A Revive that is rolled back, beside the Sandbox whose credential it renewed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RolledBackRevive {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub same_sandbox: bool,
    /// The renewed generation, and the one that follows the credential of the Sandbox.
    pub generations: (u64, Option<u64>),
    /// Whether the platform issues the credential itself.
    pub managed: bool,
}

// Rule — Only the rollback of a Revive reads what it issued, and only for the next credential of its own Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(reads => ensures rollback_reads_mint_rule(revive, reads)))]
pub fn rollback_reads_mint(revive: RolledBackRevive) -> bool {
    let next = match revive.generations.1 {
        Some(next) => next == revive.generations.0,
        None => false,
    };
    next && revive.same_sandbox
        && matches!(revive.kind, MajorOpKind::ReviveSandbox)
        && matches!(revive.phase, OpExecPhase::FencingRollback)
        && revive.managed
}

/// A stored issuance beside the operation that asks for its credential.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StoredMint<'a> {
    /// Each pair names the issuance first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub generations: (u64, u64),
    pub operations: (&'a str, &'a str),
    pub fences: (u64, u64),
    pub identity: &'a IssuanceIdentity,
    pub state: IssuanceState,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevivedMint<'a> {
    Conflict,
    /// The Revive never sent a request.
    NoDispatch,
    /// Nobody knows whether the provider issued a key.
    Unknown {
        provider_identity: &'a String,
        request_digest: &'a String,
    },
    /// The key is the one that was stored with this issuance.
    Accepted {
        provider_identity: &'a String,
    },
}

// Rule — An older issuance of the same Sandbox proves that this Revive sent none. Its own recorded request is unknown or accepted as stored. Everything else is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revived_mint_rule(mint, result)))]
pub fn revived_mint(mint: StoredMint<'_>) -> RevivedMint<'_> {
    if mint.sandboxes.0 != mint.sandboxes.1 || mint.owners.0 != mint.owners.1 {
        return RevivedMint::Conflict;
    }
    if mint.generations.0 < mint.generations.1 {
        return RevivedMint::NoDispatch;
    }
    if mint.generations.0 != mint.generations.1
        || mint.operations.0 != mint.operations.1
        || mint.fences.0 != mint.fences.1
    {
        return RevivedMint::Conflict;
    }
    match (mint.identity, mint.state) {
        (IssuanceIdentity::LegacyUnobserved, _) => RevivedMint::Conflict,
        (
            IssuanceIdentity::Prepared {
                provider_identity,
                request_digest,
            },
            IssuanceState::Unknown,
        ) => RevivedMint::Unknown {
            provider_identity,
            request_digest,
        },
        (
            IssuanceIdentity::Prepared {
                provider_identity, ..
            },
            IssuanceState::Accepted,
        ) => RevivedMint::Accepted { provider_identity },
    }
}

/// The sealed credential that was stored with an accepted issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SealedMint<'a> {
    /// Each pair names the credential first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub generations: (i64, u64),
    pub same_source: bool,
    pub key_valid: bool,
}

// Rule — A Revive revokes only a valid key that was stored for its own Sandbox, owner, source and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures sealed_mint_named_rule(credential, named)))]
pub fn sealed_mint_named(credential: SealedMint<'_>) -> bool {
    credential.sandboxes.0 == credential.sandboxes.1
        && credential.owners.0 == credential.owners.1
        && credential.generations.0 >= 0
        && credential.generations.0 as u64 == credential.generations.1
        && credential.same_source
        && credential.key_valid
}

// Rule — Only an executing Create of this Sandbox reads the first credential that the platform issued for it.
#[cfg_attr(verus_keep_ghost, verus_spec(reads => ensures create_reads_mint_rule(operation, generation, managed, reads)))]
pub fn create_reads_mint(operation: IssuingOperation, generation: u64, managed: bool) -> bool {
    managed && operation_issues(operation, generation)
}

// Rule — A Create names the recorded request of its own accepted issuance and no other one.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures created_mint_rule(mint, request)))]
pub fn created_mint(mint: StoredMint<'_>) -> Option<(&String, &String)> {
    if mint.sandboxes.0 != mint.sandboxes.1
        || mint.owners.0 != mint.owners.1
        || mint.generations.0 != mint.generations.1
        || mint.operations.0 != mint.operations.1
        || mint.fences.0 != mint.fences.1
    {
        return None;
    }
    match (mint.identity, mint.state) {
        (
            IssuanceIdentity::Prepared {
                provider_identity,
                request_digest,
            },
            IssuanceState::Accepted,
        ) => Some((provider_identity, request_digest)),
        _ => None,
    }
}

/// The opened credential that a Create publishes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct OpenedMint<'a> {
    /// Each pair names the credential first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub same_source: bool,
    /// Whether it is the key that the Create publishes.
    pub same_authority: bool,
    pub fits_connection: bool,
}

// Rule — A Create publishes only the stored credential of its own Sandbox with the same key, source and connection.
#[cfg_attr(verus_keep_ghost, verus_spec(publishes => ensures opened_mint_published_rule(credential, publishes)))]
pub fn opened_mint_published(credential: OpenedMint<'_>) -> bool {
    credential.sandboxes.0 == credential.sandboxes.1
        && credential.owners.0 == credential.owners.1
        && credential.same_source
        && credential.same_authority
        && credential.fits_connection
}

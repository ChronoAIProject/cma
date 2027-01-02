//! Decisions on persisted credential evidence read during Revive rollback.

use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("revive_issuance_rules_spec.rs");

/// A Revive that is rolled back, beside the Sandbox whose credential it renewed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RolledBackRevive<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    /// The claimed Sandbox and the Sandbox whose current credential is supplied.
    pub sandboxes: (&'a str, &'a str),
    /// The stored credential generation and the requested successor, in that order.
    pub generations: (u64, u64),
    pub source: IssuedCredentialSource<'a>,
}

// Rule — Only the rollback of a Revive reads what it issued, and only for the next credential of its own Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(reads => ensures rollback_reads_mint_rule(revive, reads)))]
pub fn rollback_reads_mint(revive: RolledBackRevive<'_>) -> bool {
    revive.sandboxes.0 == revive.sandboxes.1
        && revive.generations.0.checked_add(1) == Some(revive.generations.1)
        && matches!(revive.kind, MajorOpKind::ReviveSandbox)
        && matches!(revive.phase, OpExecPhase::FencingRollback)
        && matches!(
            revive.source,
            IssuedCredentialSource::Managed | IssuedCredentialSource::ManagedConnection { .. }
        )
}

// Rule — A required read returns its own row unchanged or the supplied refusal when the row is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issued_row_rule(observed, missing, result)))]
pub fn issued_row<T, E>(observed: Option<T>, missing: E) -> Result<T, E> {
    match observed {
        Some(row) => Ok(row),
        None => Err(missing),
    }
}

/// A stored issuance beside the rollback identified by the caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StoredReviveMint<'a> {
    /// Each pair names the stored issuance first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub generations: (u64, u64),
    pub operations: (&'a str, &'a str),
    pub fences: (u64, u64),
    /// Provider identity and request digest, when the issuance recorded both.
    pub request: Option<(&'a String, &'a String)>,
    pub accepted: bool,
}

/// The next step after reading the issuance of a held Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviveIssuanceAction<'a> {
    Conflict,
    NoDispatch,
    Unknown {
        operation: &'a str,
        provider_identity: &'a String,
        request_digest: &'a String,
    },
    ReadCredential {
        provider_identity: &'a String,
    },
}

// Rule — Without an issuance, only a missing or zero counter proves no dispatch. A stored issuance establishes its own disposition, and only the accepted request of this Revive permits reading a key.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures after_revive_issuance_rule(observed, counter_present, counter, action)
))]
pub fn after_revive_issuance<'a>(
    observed: Option<StoredReviveMint<'a>>,
    counter_present: bool,
    counter: Option<i64>,
) -> ReviveIssuanceAction<'a> {
    use ReviveIssuanceAction::{Conflict, NoDispatch, ReadCredential, Unknown};

    let Some(mint) = observed else {
        return if !counter_present || matches!(counter, Some(0)) {
            NoDispatch
        } else {
            Conflict
        };
    };
    if mint.sandboxes.0 != mint.sandboxes.1 || mint.owners.0 != mint.owners.1 {
        return Conflict;
    }
    if mint.generations.0 < mint.generations.1 {
        return NoDispatch;
    }
    if mint.generations.0 != mint.generations.1
        || mint.operations.0 != mint.operations.1
        || mint.fences.0 != mint.fences.1
    {
        return Conflict;
    }
    let Some((provider_identity, request_digest)) = mint.request else {
        return Conflict;
    };
    if mint.accepted {
        ReadCredential { provider_identity }
    } else {
        Unknown {
            operation: mint.operations.0,
            provider_identity,
            request_digest,
        }
    }
}

/// Repository access retained by a managed credential's original connection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuedRepositoryAccess {
    PublicWrite,
    PrivateRead,
}

/// The stored fields that distinguish one credential source from another.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuedCredentialSource<'a> {
    Managed,
    ManagedConnection {
        service: &'a str,
        connection: &'a str,
        access: IssuedRepositoryAccess,
        repository: &'a str,
    },
    Provided(&'a str),
    Binding {
        id: &'a str,
        tool_endpoint: Option<&'a str>,
    },
}

// Rule — A returned sealed mint belongs to the exact Sandbox, owner, generation and complete credential source, and its issuer must recognize the key format.
#[cfg_attr(verus_keep_ghost, verus_spec(named =>
    ensures sealed_mint_custody_rule(sandboxes, owners, generations, sources, key_valid, named)
))]
pub fn sealed_mint_custody(
    sandboxes: (&str, &str),
    owners: (&str, &str),
    generations: (i64, u64),
    sources: (IssuedCredentialSource<'_>, IssuedCredentialSource<'_>),
    key_valid: bool,
) -> bool {
    use IssuedCredentialSource::{Binding, Managed, ManagedConnection, Provided};

    let same_source = match sources {
        (Managed, Managed) => true,
        (
            ManagedConnection {
                service,
                connection,
                access,
                repository,
            },
            ManagedConnection {
                service: expected_service,
                connection: expected_connection,
                access: expected_access,
                repository: expected_repository,
            },
        ) => {
            service == expected_service
                && connection == expected_connection
                && matches!(
                    (access, expected_access),
                    (
                        IssuedRepositoryAccess::PublicWrite,
                        IssuedRepositoryAccess::PublicWrite
                    ) | (
                        IssuedRepositoryAccess::PrivateRead,
                        IssuedRepositoryAccess::PrivateRead
                    )
                )
                && repository == expected_repository
        }
        (Provided(key), Provided(expected_key)) => key == expected_key,
        (
            Binding { id, tool_endpoint },
            Binding {
                id: expected_id,
                tool_endpoint: expected_endpoint,
            },
        ) => {
            id == expected_id
                && match (tool_endpoint, expected_endpoint) {
                    (None, None) => true,
                    (Some(endpoint), Some(expected)) => endpoint == expected,
                    _ => false,
                }
        }
        _ => false,
    };
    sandboxes.0 == sandboxes.1
        && owners.0 == owners.1
        && generations.0 >= 0
        && generations.0 as u64 == generations.1
        && same_source
        && key_valid
}

//! Validation of non-secret, durable Sandbox credential and retirement authority.

use crate::credential_endpoint::valid_binding_tool_endpoint;
use crate::lease::ActiveOpLease;
use crate::status::SandboxStatus;
use cma_types::nonblank;
use cma_types::resource_access::digest_valid;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_credential_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CredentialSource<'a> {
    Managed,
    Provided(&'a str),
    Binding {
        identifier_valid: bool,
        endpoint: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecordedCredential<'a> {
    pub generation: u64,
    pub provider_key: &'a str,
    pub provider_version: i64,
    pub expiry: &'a str,
    pub grant_fingerprint: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementCredential<'a> {
    pub granted_at_ms: u64,
    pub scope: &'a [u8; 32],
    pub generation: Option<u64>,
}

// Rule — The managed path is allowed only while the numbered retirement still owns work.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_credential_route_result(status, held, managed, valid)))]
pub fn retirement_credential_route(
    status: SandboxStatus,
    held: Option<&ActiveOpLease>,
    managed: bool,
) -> bool {
    matches!(status, SandboxStatus::Retiring) && held.is_some() && managed
}

// Rule — Legacy and numbered retirement authority retain their exact scope and freshness requirements.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_credential_admission_result(newer_than_ms, scope, previous, updated, &candidate, valid)))]
pub fn retirement_credential_admission(
    newer_than_ms: u64,
    scope: &[u8; 32],
    previous: Option<u64>,
    updated: bool,
    candidate: RetirementCredential<'_>,
) -> bool {
    match (candidate.generation, previous) {
        (None, prior) => {
            prior.is_none() && candidate.granted_at_ms > newer_than_ms && candidate.scope == scope
        }
        (Some(next), Some(prior)) => {
            candidate.scope == scope
                && next >= prior
                && (next > prior || candidate.granted_at_ms > newer_than_ms || updated)
        }
        (Some(_), None) => {
            updated || (candidate.scope == scope && candidate.granted_at_ms > newer_than_ms)
        }
    }
}

// Rule — Validate the exact retained credential-source variant.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_credential_source_result(source, valid)))]
pub fn sandbox_credential_source(source: CredentialSource<'_>) -> bool {
    match source {
        CredentialSource::Managed => true,
        CredentialSource::Provided(digest) => digest_valid(digest),
        CredentialSource::Binding {
            identifier_valid,
            endpoint,
        } => identifier_valid && valid_binding_tool_endpoint(endpoint),
    }
}

// Rule — Recognize the fixed supplied-key receipt prefix and the exact lowercase digest bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures supplied_credential_key_result(key@, expected@, valid)))]
pub fn supplied_credential_key(key: &[u8], expected: &[u8]) -> bool {
    let prefix = [b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'];
    if key.len() != 73
        || !key.starts_with(&prefix)
        || (!expected.is_empty() && expected.len() != 64)
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= 64,
            key.len() == 73,
            expected.len() == 0 || expected.len() == 64,
            supplied_prefix().is_prefix_of(key@),
            forall |i: int| 0 <= i < index ==> supplied_digest_at(key@, expected@, i),
        decreases 64 - index,
    ))]
    while index < 64 {
        let byte = key[9 + index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || (!expected.is_empty() && byte != expected[index])
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!supplied_digest_at(key@, expected@, index as int)); }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(supplied_digest_at(key@, expected@, index as int)); }
        index += 1;
    }
    true
}

// Rule — Verify the retained issuer receipt for the selected credential source.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_credential_accepts_result(source, &authority, valid)))]
pub fn sandbox_credential_accepts(
    source: CredentialSource<'_>,
    authority: RecordedCredential<'_>,
) -> bool {
    match source {
        CredentialSource::Managed => !authority.expiry.as_bytes().is_empty(),
        CredentialSource::Binding { .. } => {
            let none: &[u8] = &[];
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(none@ =~= seq![]); }
            sandbox_credential_source(source)
                && supplied_credential_key(authority.provider_key.as_bytes(), none)
                && authority.provider_version == 1
                && authority.expiry.as_bytes().is_empty()
        }
        CredentialSource::Provided(digest) => {
            sandbox_credential_source(source)
                && supplied_credential_key(authority.provider_key.as_bytes(), digest.as_bytes())
                && authority.provider_version == 1
                && authority.expiry.as_bytes().is_empty()
        }
    }
}

// Rule — Keep the original issuer authority, nonzero reserved generation and grant fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_credential_authority_result(source, &authority, reserved, valid)))]
pub fn sandbox_credential_authority(
    source: CredentialSource<'_>,
    authority: RecordedCredential<'_>,
    reserved: u64,
) -> bool {
    sandbox_credential_accepts(source, authority)
        && authority.generation > 0
        && authority.generation <= reserved
        && nonblank(authority.provider_key)
        && authority.provider_version > 0
        && digest_valid(authority.grant_fingerprint)
}

// Rule — Only the managed source admits owner service grants and scope revisions.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_credential_access_result(source, grants, scope, valid)))]
pub fn sandbox_credential_access<G, S>(
    source: CredentialSource<'_>,
    grants: &[G],
    scope: Option<&S>,
) -> bool {
    matches!(source, CredentialSource::Managed) || (grants.is_empty() && scope.is_none())
}

// Rule — Delivered custody requires the current receipt and pending custody must bind the reserved generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_credential_delivery_result(delivered, current, pending, reserved, valid)))]
pub fn sandbox_credential_delivery<C>(
    delivered: bool,
    current: Option<&C>,
    pending: Option<u64>,
    reserved: u64,
) -> bool {
    delivered == current.is_some()
        && match pending {
            Some(pending) => pending == reserved,
            None => true,
        }
}

// Rule — Retained revocation debt must name a nonblank provider key distinct from both live keys.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_credential_debt_result(debt, current, pending, valid)))]
pub fn sandbox_credential_debt(debt: &str, current: Option<&str>, pending: Option<&str>) -> bool {
    nonblank(debt)
        && match current {
            Some(key) => key != debt,
            None => true,
        }
        && match pending {
            Some(key) => key != debt,
            None => true,
        }
}

// Rule — Validate the exact reserved work fence and any prepared installation digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_credential_work_result(fence, installation, valid)))]
pub fn sandbox_credential_work(fence: u64, installation: Option<&str>) -> bool {
    fence > 0
        && match installation {
            Some(digest) => digest_valid(digest),
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecordedRetirementRecovery<'a> {
    pub newer_than_ms: u64,
    pub expected_scope: &'a [u8; 32],
    pub previous_generation: Option<u64>,
    pub authorization_updated: bool,
    pub admitted: Option<RetirementCredential<'a>>,
}

// Rule — An absent recovery is allowed, while a retained one must hold the original retirement and consent.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_retirement_recovery_result(status, held, managed, recovery, valid)))]
pub fn sandbox_retirement_recovery(
    status: SandboxStatus,
    held: Option<&ActiveOpLease>,
    managed: bool,
    recovery: Option<RecordedRetirementRecovery<'_>>,
) -> bool {
    let Some(recovery) = recovery else {
        return true;
    };
    retirement_credential_route(status, held, managed)
        && match recovery.admitted {
            Some(admitted) => retirement_credential_admission(
                recovery.newer_than_ms,
                recovery.expected_scope,
                recovery.previous_generation,
                recovery.authorization_updated,
                admitted,
            ),
            None => true,
        }
}

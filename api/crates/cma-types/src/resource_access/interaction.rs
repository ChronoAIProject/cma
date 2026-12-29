//! Current scope and grant evidence for interactive access.
use super::{ShareMode, SharingIsolation};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interaction_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ShareFacts<'a> {
    pub id_trimmed: usize,
    pub person: Option<&'a str>,
    pub owner_trimmed: usize,
    pub issuer: Option<&'a str>,
    pub agent: bool,
    pub selector_trimmed: usize,
    pub target_bytes: usize,
    pub target_trimmed: usize,
    pub mode: ShareMode,
    pub link_valid: Option<bool>,
    pub revision: u64,
    pub created: Option<u64>,
    pub revoked: Option<Option<u64>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == share_rule(s)))]
pub fn valid_share(s: ShareFacts<'_>) -> bool {
    let Some(person) = s.person else {
        return false;
    };
    if s.id_trimmed == 0
        || s.owner_trimmed == 0
        || s.selector_trimmed == 0
        || s.issuer != Some(person)
    {
        return false;
    }
    match s.link_valid {
        Some(valid) => {
            if !valid || s.target_bytes != 0 || !s.agent || matches!(s.mode, ShareMode::OrgRoles) {
                return false;
            }
        }
        None => {
            if s.target_trimmed == 0 || matches!(s.mode, ShareMode::ViewWrite) {
                return false;
            }
        }
    }
    if s.revision == 0 || s.revision > i64::MAX as u64 {
        return false;
    }
    let Some(created) = s.created else {
        return false;
    };
    match s.revoked {
        None => true,
        Some(None) => false,
        Some(Some(revoked)) => revoked >= created,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Grant<'a> {
    pub valid: bool,
    pub owner: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub target: &'a str,
    pub mode: ShareMode,
    pub link: bool,
    pub revoked: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScopeFacts<'a> {
    pub owner: Option<&'a str>,
    pub sandbox: &'a str,
    pub covers: bool,
    pub isolation: SharingIsolation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SafetyError {
    NotFound,
    UnsafeInteractiveShare,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures safety_rule(candidate, scope, current@, r)))]
pub fn safe(
    candidate: Grant<'_>,
    scope: ScopeFacts<'_>,
    current: &[Grant<'_>],
) -> Result<(), SafetyError> {
    if !candidate.valid || candidate.owner != scope.owner || !scope.covers {
        return Err(SafetyError::NotFound);
    }
    if candidate.link
        || matches!(candidate.mode, ShareMode::View)
        || candidate.sandbox.is_some()
        || matches!(scope.isolation, SharingIsolation::IndependentlyIsolated)
        || current.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == supports(candidate, scope.sandbox, *grant)))]
            |grant| {
                grant.valid
                    && grant.owner == candidate.owner
                    && grant.target == candidate.target
                    && matches!(grant.mode, ShareMode::OrgRoles)
                    && !grant.revoked
                    && grant.sandbox == Some(scope.sandbox)
            },
        )
    {
        Ok(())
    } else {
        Err(SafetyError::UnsafeInteractiveShare)
    }
}

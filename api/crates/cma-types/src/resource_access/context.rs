#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("context_spec.rs");
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::SubjectId;

/// A read or stream must obtain new evidence at or before this deadline.
pub const MAX_MEMBERSHIP_AGE: Duration = Duration::from_secs(60);

/// A nonsecret identity for one authenticated credential context. It must change
/// on credential replacement and include the configured issuer. No raw token
/// or credential custody is serialized into an Agent, share or command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialContext {
    pub issuer: String,
    pub subject: SubjectId,
    pub credential_id: String,
}

impl CredentialContext {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures credential_validation(self, r)))]
    pub fn validate(&self) -> Result<(), MembershipError> {
        evidence(
            if crate::text::nonblank(self.issuer.as_str()) {
                1
            } else {
                0
            },
            if crate::text::nonblank(self.subject.as_str()) {
                1
            } else {
                0
            },
            if crate::text::nonblank(self.credential_id.as_str()) {
                1
            } else {
                0
            },
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures evidence_result(issuer, subject, credential, r)))]
pub fn evidence(issuer: usize, subject: usize, credential: usize) -> Result<(), MembershipError> {
    if issuer == 0 || subject == 0 || credential == 0 {
        return Err(MembershipError::InvalidEvidence);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum OrganizationRole {
    Admin,
    Member,
    Viewer,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum MembershipError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("organization membership is not available to this principal")
    )]
    NotMember,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("organization authorization evidence is invalid")
    )]
    InvalidEvidence,
    #[cfg_attr(
        not(verus_keep_ghost),
        error(
            "organization authorization is unavailable; retry after the identity provider recovers"
        )
    )]
    Unavailable,
}

/// Trusted custody selection; never deserialized from a public request or audit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialSource<Time = SystemTime> {
    /// Authority established by an existing retained sign-in or internal adapter.
    Retained,
    /// Exact actor grant independently verified by the authentication adapter.
    /// Attribution alone cannot turn a retained login into delegated authority.
    Delegated { grant_digest: [u8; 32] },
    /// Authority confined to one retained external binding.
    Binding,
    /// Exact independently presented credential; cannot borrow sign-in custody.
    Independent { expires_at: Option<Time> },
    /// A request admitted by the configured identity proxy. Its immutable
    /// permission ceiling and owner credential incarnation are retained by the
    /// authentication adapter, independently of browser-session authority.
    IdentityProxy { grant_digest: [u8; 32] },
    /// Authority for one exact read, with no renewable or durable credential custody.
    RequestBoundRead { expires_at: Time },
}

impl CredentialSource {
    /// Called by trusted authentication after validating the named actor grant.
    // formal: no decision — Derive the delegated grant digest with its custody prefix.
    pub fn delegated(grant_id: &str) -> Self {
        use sha2::{Digest, Sha256};
        Self::Delegated {
            grant_digest: Sha256::digest(format!("cma-delegated-custody\0{grant_id}").as_bytes())
                .into(),
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for OrganizationRole { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for OrganizationRole { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for MembershipError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for MembershipError {}

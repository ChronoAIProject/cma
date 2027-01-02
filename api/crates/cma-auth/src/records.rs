//! Shared values used by authentication and its persistence adapter.

use std::time::SystemTime;

use layer2_core::{Authorization, StoreError, SubjectId};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroize;

use super::access_renewal::{
    renewal_source, verification_step, VerificationPoint, VerificationStep,
};
use super::auth::expiry_is_live;
use super::fencing::{RefreshLeaseFacts, SubjectFencing};
use super::profile::Profile;

pub use super::fencing::next_auth_counter;

/// A secret value that redacts diagnostics and clears owned bytes on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "SecretValue(<redacted {} bytes>)", self.0.len())
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// One-way identifier for a secret presented by a browser.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SecretDigest([u8; 32]);

impl SecretDigest {
    pub fn identify(domain: &str, value: &str) -> Self {
        let mut digest = Sha256::new();
        digest.update(domain.as_bytes());
        digest.update([0]);
        digest.update(value.as_bytes());
        Self(digest.finalize().into())
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for SecretDigest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SecretDigest(<one-way>)")
    }
}

#[derive(Debug, Clone)]
pub struct BrowserLogin {
    pub id: SecretDigest,
    pub subject: SubjectId,
    pub expires_at: SystemTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableSubjectTokens {
    pub access_token: SecretValue,
    pub refresh_token: Option<SecretValue>,
    pub expires_at: SystemTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubjectRefreshLease {
    pub holder: String,
    pub expires_at: SystemTime,
}

/// Provider binding and its per-binding proof key, sealed separately at rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessHandle {
    pub binding_id: SecretValue,
    pub signing_key: SecretValue,
}

#[derive(Debug, Clone)]
pub struct SubjectAuthState {
    pub subject: SubjectId,
    pub incarnation: String,
    pub revision: u64,
    pub token_generation: u64,
    pub refresh_lease: Option<SubjectRefreshLease>,
    pub authorization: Authorization,
    pub profile: Profile,
    pub tokens: Option<DurableSubjectTokens>,
    pub access_handle: Option<AccessHandle>,
}

impl SubjectAuthState {
    // formal: core — Prefer a nonblank sign-in credential over a stored binding. | access_renewal::renewal_source
    pub fn renewal(&self) -> crate::person_access::Renewal {
        let refresh = self
            .tokens
            .as_ref()
            .and_then(|tokens| tokens.refresh_token.as_ref())
            .map(|token| token.expose().trim());
        renewal_source(refresh, self.access_handle.is_some())
    }

    // formal: core — Require nonblank text and a live token under rules::browser_expiry_is_live. | access_renewal::verification_step
    pub(crate) fn usable_tokens(&self, now: SystemTime) -> Option<&DurableSubjectTokens> {
        self.tokens.as_ref().filter(|tokens| {
            verification_step(VerificationPoint::Usable {
                live: expiry_is_live(tokens.expires_at, now),
                blank: tokens.access_token.expose().trim().is_empty(),
            }) == VerificationStep::Token
        })
    }

    pub fn new(
        subject: SubjectId,
        authorization: Authorization,
        profile: Profile,
        tokens: Option<DurableSubjectTokens>,
    ) -> Self {
        Self {
            subject,
            incarnation: super::token::random_token(),
            revision: 1,
            token_generation: 1,
            refresh_lease: None,
            authorization,
            profile,
            tokens,
            access_handle: None,
        }
    }

    // formal: core — Report a missing token from person_access::complete_row before any error from fencing::SubjectFencing::validate. | access_renewal::verification_step
    pub fn validate(&self) -> Result<(), StoreError> {
        let fence = self.fencing().validate();
        match verification_step(VerificationPoint::Record {
            handle: self.access_handle.is_some(),
            token: self.tokens.is_some(),
            fenced: fence.is_ok(),
        }) {
            VerificationStep::MissingToken => Err(StoreError::Malformed(
                "subject access token is missing".into(),
            )),
            VerificationStep::Return => Ok(()),
            _ => fence,
        }
    }

    // formal: core — Read the stored fields before checking the exact replacement revision and refusal order. | fencing::SubjectFencing::validate_replacement
    pub fn validate_replacement(&self, expected_revision: u64) -> Result<(), StoreError> {
        self.validate()?;
        self.fencing().validate_replacement(expected_revision)
    }

    // formal: core — Use rules::browser_expiry_is_live against the epoch with the trimmed identifiers and token presence. | access_renewal::fencing_fields
    fn fencing(&self) -> SubjectFencing {
        let (incarnation_has_text, lease) = super::access_renewal::fencing_fields(
            self.incarnation.trim(),
            self.refresh_lease.as_ref().map(|lease| {
                (
                    lease.holder.trim(),
                    expiry_is_live(lease.expires_at, SystemTime::UNIX_EPOCH),
                )
            }),
            self.tokens.is_some(),
        );
        SubjectFencing {
            incarnation_has_text,
            revision: self.revision,
            token_generation: self.token_generation,
            refresh_lease: lease.map(|(holder_has_text, after_epoch, has_tokens)| {
                RefreshLeaseFacts {
                    holder_has_text,
                    after_epoch,
                    has_tokens,
                }
            }),
        }
    }
}

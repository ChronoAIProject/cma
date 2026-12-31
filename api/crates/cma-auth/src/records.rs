//! Shared values used by authentication and its persistence adapter.

use std::time::SystemTime;

use layer2_core::{Authorization, StoreError, SubjectId};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroize;

use super::fencing::{observe_subject_fencing, SubjectFencing};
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
}

impl SubjectAuthState {
    // formal: core — Read the original clock and access text and return the exact token only on acceptance. | standing_rules::browser_token_is_usable
    pub(crate) fn usable_tokens(&self, now: SystemTime) -> Option<&DurableSubjectTokens> {
        self.tokens.as_ref().filter(|tokens| {
            crate::standing_rules::browser_token_is_usable(
                tokens.access_token.expose(),
                tokens
                    .expires_at
                    .duration_since(now)
                    .ok()
                    .map(|left| left.as_nanos()),
            )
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
        }
    }

    // formal: core — Read the stored incarnation and refresh lease before validating the normalized fencing fields. | fencing::SubjectFencing::validate
    pub fn validate(&self) -> Result<(), StoreError> {
        self.fencing().validate()
    }

    // formal: core — Read the stored fields before checking the exact replacement revision and refusal order. | fencing::SubjectFencing::validate_replacement
    pub fn validate_replacement(&self, expected_revision: u64) -> Result<(), StoreError> {
        self.fencing().validate_replacement(expected_revision)
    }

    // formal: core — Project the stored lease's clock reading and apply the proved fencing observation. | fencing::observe_subject_fencing
    fn fencing(&self) -> SubjectFencing {
        let lease = self.refresh_lease.as_ref().map(|lease| {
            let since_epoch = lease
                .expires_at
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .map(|duration| (duration.as_secs(), duration.subsec_nanos()));
            (lease.holder.as_str(), since_epoch)
        });
        observe_subject_fencing(
            &self.incarnation,
            self.revision,
            self.token_generation,
            lease,
            self.tokens.is_some(),
        )
    }
}

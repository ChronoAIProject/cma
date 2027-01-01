use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_credential_spec.rs");

/// Provider-verified version of the owner authority used to revoke an exact key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetirementAuthorityVersion {
    pub grant: [u8; 16],
    pub scope: [u8; 32],
    pub granted_at_ms: u64,
    pub token_generation: Option<u64>,
}

impl Serialize for RetirementAuthorityVersion {
    // formal: no decision — Serialize the retained fields through their Serde representation.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        wire::RetirementAuthorityVersion {
            grant: self.grant,
            scope: self.scope,
            granted_at_ms: self.granted_at_ms,
            token_generation: self.token_generation,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RetirementAuthorityVersion {
    // formal: no decision — Deserialize the retained fields through their Serde representation.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored = wire::RetirementAuthorityVersion::deserialize(deserializer)?;
        Ok(Self {
            grant: stored.grant,
            scope: stored.scope,
            granted_at_ms: stored.granted_at_ms,
            token_generation: stored.token_generation,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetirementCredentialRecovery {
    pub newer_than_ms: u64,
    pub expected_scope: [u8; 32],
    pub previous_token_generation: Option<u64>,
    pub authorization_updated: bool,
    pub admitted: Option<RetirementAuthorityVersion>,
}

impl Serialize for RetirementCredentialRecovery {
    // formal: no decision — Serialize the retained fields through their Serde representation.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        wire::RetirementCredentialRecovery {
            newer_than_ms: self.newer_than_ms,
            expected_scope: self.expected_scope,
            previous_token_generation: self.previous_token_generation,
            authorization_updated: self.authorization_updated,
            admitted: self.admitted,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RetirementCredentialRecovery {
    // formal: no decision — Deserialize the retained fields through their Serde representation.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored = wire::RetirementCredentialRecovery::deserialize(deserializer)?;
        Ok(Self {
            newer_than_ms: stored.newer_than_ms,
            expected_scope: stored.expected_scope,
            previous_token_generation: stored.previous_token_generation,
            authorization_updated: stored.authorization_updated,
            admitted: stored.admitted,
        })
    }
}

mod wire {
    use super::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct RetirementAuthorityVersion {
        pub(super) grant: [u8; 16],
        pub(super) scope: [u8; 32],
        pub(super) granted_at_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(super) token_generation: Option<u64>,
    }

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct RetirementCredentialRecovery {
        pub(super) newer_than_ms: u64,
        pub(super) expected_scope: [u8; 32],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(super) previous_token_generation: Option<u64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pub(super) authorization_updated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(super) admitted: Option<super::RetirementAuthorityVersion>,
    }
}

impl RetirementCredentialRecovery {
    /// Replace a saved admission only with independently verified current authority.
    /// Legacy admissions carry the full consent digest in place of the required scope.
    #[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retirement_credential_replacement(self, authority, next)))]
    pub fn replacement_admission(self, authority: RetirementAuthorityVersion) -> Option<Self> {
        let previous = self.admitted?;
        let generation = authority.token_generation?;
        if let Some(old_generation) = previous.token_generation {
            let same_consent = authority.granted_at_ms == previous.granted_at_ms
                && authority.grant == previous.grant;
            let newer_consent = authority.granted_at_ms > previous.granted_at_ms;
            if authority.scope != previous.scope
                || generation < old_generation
                || !(newer_consent || (same_consent && generation > old_generation))
            {
                return None;
            }
        } else if authority.granted_at_ms <= previous.granted_at_ms {
            return None;
        }
        let replacement = Self {
            newer_than_ms: previous.granted_at_ms,
            expected_scope: authority.scope,
            previous_token_generation: previous.token_generation,
            authorization_updated: false,
            admitted: Some(authority),
        };
        if replacement.admits(authority) {
            Some(replacement)
        } else {
            None
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_credential_admission(self, authority, allowed)))]
    pub fn admits(&self, authority: RetirementAuthorityVersion) -> bool {
        let Some(generation) = authority.token_generation else {
            return self.previous_token_generation.is_none()
                && authority.granted_at_ms > self.newer_than_ms
                && authority.scope == self.expected_scope;
        };
        if let Some(previous) = self.previous_token_generation {
            return authority.scope == self.expected_scope
                && generation >= previous
                && (generation > previous
                    || authority.granted_at_ms > self.newer_than_ms
                    || self.authorization_updated);
        }
        // Retained rows may contain the hash of the entire historical consent.
        // A verified authorization update can recheck the actual Sandbox scope.
        self.authorization_updated
            || (authority.scope == self.expected_scope
                && authority.granted_at_ms > self.newer_than_ms)
    }
}

use std::time::SystemTime;

use crate::{Caller, SubjectId};

use super::ResourceActor;

pub use cma_types::resource_access::{
    CredentialContext, CredentialSource, MembershipError, OrganizationRole, MAX_MEMBERSHIP_AGE,
};

/// A live provider observation bound to the exact requesting authority. The
/// start time bounds the observation even if the provider response is delayed.
/// This type deliberately cannot be deserialized from client or audit data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizationMembership {
    pub credential: CredentialContext,
    pub organization: SubjectId,
    pub role: OrganizationRole,
    pub observed_at: SystemTime,
    pub expires_at: SystemTime,
    monotonic_deadline: tokio::time::Instant,
}

impl OrganizationMembership {
    pub fn new(
        credential: CredentialContext,
        organization: SubjectId,
        role: OrganizationRole,
        observed_at: SystemTime,
        credential_expires_at: SystemTime,
    ) -> Result<Self, MembershipError> {
        credential.validate()?;
        if organization.as_str().trim().is_empty() {
            return Err(MembershipError::InvalidEvidence);
        }
        let expires_at = observed_at
            .checked_add(MAX_MEMBERSHIP_AGE)
            .ok_or(MembershipError::InvalidEvidence)?
            .min(credential_expires_at);
        if expires_at <= observed_at {
            return Err(MembershipError::InvalidEvidence);
        }
        Ok(Self {
            credential,
            organization,
            role,
            observed_at,
            expires_at,
            monotonic_deadline: tokio::time::Instant::now()
                + expires_at
                    .duration_since(observed_at)
                    .map_err(|_| MembershipError::InvalidEvidence)?,
        })
    }

    /// Tighten the lifetime to include provider IO. This can never extend it.
    pub fn bound_monotonic_deadline(&mut self, deadline: tokio::time::Instant) {
        self.monotonic_deadline = self.monotonic_deadline.min(deadline);
    }

    pub fn monotonic_deadline(&self) -> tokio::time::Instant {
        self.monotonic_deadline
    }

    pub fn is_current(&self, credential: &CredentialContext, now: SystemTime) -> bool {
        tokio::time::Instant::now() < self.monotonic_deadline
            && &self.credential == credential
            && self.credential.validate().is_ok()
            && !self.organization.as_str().trim().is_empty()
            && self.observed_at <= now
            && now < self.expires_at
            && self
                .expires_at
                .duration_since(self.observed_at)
                .is_ok_and(|age| age <= MAX_MEMBERSHIP_AGE)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Trusted request context. A failed organization lookup does not remove
/// independent personal access, and custody remains with the actual caller.
pub struct CallerContext {
    pub credential_source: CredentialSource,
    pub caller: Caller,
    pub credential: CredentialContext,
    pub actor: ResourceActor,
    pub memberships: Vec<OrganizationMembership>,
}

impl CallerContext {
    /// The credential may expire before a resource/membership proof does.
    pub fn credential_deadline(&self) -> Option<tokio::time::Instant> {
        let expires_at = match self.credential_source {
            CredentialSource::Independent {
                expires_at: Some(expiry),
            }
            | CredentialSource::RequestBoundRead { expires_at: expiry } => expiry,
            _ => return None,
        };
        let now = tokio::time::Instant::now();
        Some(
            now.checked_add(
                expires_at
                    .duration_since(SystemTime::now())
                    .unwrap_or_default(),
            )
            .unwrap_or(now),
        )
    }

    /// Attribution is supplied by trusted authentication, including explicitly
    /// verified retained actor grants. Channel metadata alone is not a principal.
    pub fn validate_principal(&self) -> bool {
        !matches!(self.credential_source, CredentialSource::RequestBoundRead { expires_at } if expires_at <= SystemTime::now())
            && self.credential.validate().is_ok()
            && self.caller.subject == self.credential.subject
            && match &self.actor {
                ResourceActor::Trigger { subject, .. } => subject == &self.caller.subject,
                actor => actor.ordinary_subject() == Some(&self.caller.subject),
            }
            && match (&self.actor, self.credential_source) {
                (
                    ResourceActor::Api {
                        delegation_id: Some(grant),
                        ..
                    },
                    source,
                ) => source == CredentialSource::delegated(grant),
                (_, CredentialSource::Delegated { .. }) => false,
                _ => true,
            }
    }
}

#[cfg(test)]
mod delegation_tests {
    use super::*;
    use crate::{Authorization, Capability};

    fn context() -> CallerContext {
        CallerContext {
            credential_source: CredentialSource::delegated("grant-a"),
            caller: Caller::new(
                SubjectId::new("alice"),
                Authorization::new([Capability::UseOwnSandboxes]),
            ),
            credential: CredentialContext {
                issuer: "provider".into(),
                subject: SubjectId::new("alice"),
                credential_id: "credential".into(),
            },
            actor: ResourceActor::Api {
                subject: SubjectId::new("alice"),
                delegation_id: Some("grant-a".into()),
            },
            memberships: vec![],
        }
    }

    #[test]
    fn actor_delegation_requires_exact_trusted_custody_and_matching_subject() {
        let original = context();
        assert!(original.validate_principal());
        for source in [
            CredentialSource::Retained,
            CredentialSource::Binding,
            CredentialSource::Independent { expires_at: None },
            CredentialSource::delegated("grant-b"),
        ] {
            let mut changed = original.clone();
            changed.credential_source = source;
            assert!(!changed.validate_principal());
        }
        let mut changed = original.clone();
        changed.actor = ResourceActor::Api {
            subject: SubjectId::new("bob"),
            delegation_id: Some("grant-a".into()),
        };
        assert!(!changed.validate_principal());
        changed.actor = ResourceActor::Api {
            subject: SubjectId::new("alice"),
            delegation_id: None,
        };
        assert!(!changed.validate_principal());
    }
}

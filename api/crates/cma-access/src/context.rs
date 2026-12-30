use std::time::{SystemTime, UNIX_EPOCH};

use cma_types::{Caller, SubjectId};

use super::ResourceActor;
use crate::rules::{self, MembershipFreshness};

use cma_types::resource_access::{
    CredentialContext, CredentialSource, MembershipError, OrganizationRole, MAX_MEMBERSHIP_AGE,
};

// formal: blocked — Read a signed offset around the Unix epoch. | clock projection | SystemTime::duration_since and SystemTimeError::duration supply the opaque time offset used by membership_expiry and earliest_deadline. | authorization::membership_constructor_caps_lifetime_and_refuses_empty_windows
pub(crate) fn wall_nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    }
}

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
    // formal: blocked — Reject invalid principal evidence and cap the observation at the first expiration. | membership window | CredentialContext::validate checks identity and membership_expiry selects the exact live bound. SystemTime::checked_add, SystemTime::duration_since and Tokio Instant project it to the clocks. | authorization::membership_has_a_fixed_expiry_and_mutations_need_new_evidence
    pub fn new(
        credential: CredentialContext,
        organization: SubjectId,
        role: OrganizationRole,
        observed_at: SystemTime,
        credential_expires_at: SystemTime,
    ) -> Result<Self, MembershipError> {
        credential.validate()?;
        let observation_limit = observed_at
            .checked_add(MAX_MEMBERSHIP_AGE)
            .map(|limit| (wall_nanos(limit), limit));
        let observed = wall_nanos(observed_at);
        let credential_limit = wall_nanos(credential_expires_at);
        let expiry = rules::membership_expiry(
            !organization.as_str().trim().is_empty(),
            observed,
            observation_limit.map(|(nanos, _)| nanos),
            credential_limit,
        )
        .ok_or(MembershipError::InvalidEvidence)?;
        let expires_at = match observation_limit {
            Some((nanos, limit)) if nanos == expiry => limit,
            _ => credential_expires_at,
        };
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
    // formal: core — Compare the existing Tokio deadline with the supplied deadline and retain the earlier value. | rules::earliest_deadline
    pub fn bound_monotonic_deadline(&mut self, deadline: tokio::time::Instant) {
        self.monotonic_deadline = earliest_monotonic(Some(self.monotonic_deadline), deadline);
    }

    // formal: no decision — Return the retained monotonic deadline.
    pub fn monotonic_deadline(&self) -> tokio::time::Instant {
        self.monotonic_deadline
    }

    // formal: core — Compare the retained credential and clocks and check the exact evidence lifetime in nanoseconds. | rules::membership_current
    pub fn is_current(&self, credential: &CredentialContext, now: SystemTime) -> bool {
        rules::membership_current(
            MembershipFreshness {
                monotonic_live: tokio::time::Instant::now() < self.monotonic_deadline,
                exact_credential: &self.credential == credential,
                credential_valid: self.credential.validate().is_ok(),
                organization_named: !self.organization.as_str().trim().is_empty(),
                observed_by_now: self.observed_at <= now,
                before_expiry: now < self.expires_at,
                age_nanos: self
                    .expires_at
                    .duration_since(self.observed_at)
                    .ok()
                    .map(|age| age.as_nanos()),
            },
            MAX_MEMBERSHIP_AGE.as_nanos(),
        )
    }
}

// formal: core — Convert the two Tokio instants into a signed offset and select the earlier instant. | rules::earliest_deadline
pub(crate) fn earliest_monotonic(
    retained: Option<tokio::time::Instant>,
    supplied: tokio::time::Instant,
) -> tokio::time::Instant {
    let Some(retained) = retained else {
        return supplied;
    };
    let retained_offset = match retained
        .into_std()
        .checked_duration_since(supplied.into_std())
    {
        Some(duration) => duration.as_nanos() as i128,
        None => -(supplied.duration_since(retained).as_nanos() as i128),
    };
    if rules::earliest_deadline(Some(retained_offset), 0) == 0 {
        supplied
    } else {
        retained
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
    // formal: blocked — Read the credential deadline without extending already expired authority. | credential window | SystemTime::duration_since and tokio::time::Instant::checked_add supply the clock values. credential_expiration preserves the exact expiry of the permitted credential variants. projected_credential_deadline proves the expiration and overflow fallback. | request_read::credential_deadline_retains_only_expiring_custody_and_falls_back_at_expiry
    pub fn credential_deadline(&self) -> Option<tokio::time::Instant> {
        let expires_at = rules::credential_expiration(&self.credential_source)?;
        let now = tokio::time::Instant::now();
        let projected = expires_at
            .duration_since(SystemTime::now())
            .ok()
            .and_then(|remaining| now.checked_add(remaining));
        Some(rules::projected_credential_deadline(now, projected))
    }

    /// Attribution is supplied by trusted authentication, including explicitly
    /// verified retained actor grants. Channel metadata alone is not a principal.
    // formal: blocked — Bind eligibility to credential, caller, actor and delegated custody exactly. | credential custody | SystemTime::now supplies request expiry and CredentialSource::delegated derives the trusted grant identity through Sha256. principal_actor_matches, actor_delegation, principal_identity and authorize_principal check attribution, identity and delegation custody in order. | authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    pub fn validate_principal(&self) -> bool {
        let unexpired = rules::request_bound_expiration(&self.credential_source)
            .is_none_or(|expires_at| expires_at > SystemTime::now());
        let valid_custody = unexpired && self.credential.validate().is_ok();
        let actor = rules::principal_actor_matches(&self.actor, &self.caller.subject);
        let identity = rules::principal_identity(
            unexpired,
            valid_custody,
            rules::same_subject(&self.caller.subject, &self.credential.subject),
            actor,
        );
        rules::authorize_principal(identity, || {
            let grant = rules::actor_delegation(&self.actor).map(CredentialSource::delegated);
            rules::delegation_custody(&self.credential_source, grant.as_ref())
        })
    }
}

#[cfg(test)]
mod delegation_tests {
    use super::*;
    use cma_types::{Authorization, Capability};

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

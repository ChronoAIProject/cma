use std::time::{SystemTime, UNIX_EPOCH};

use cma_types::{Caller, SubjectId};

use super::ResourceActor;
use crate::rules::{self, MembershipFreshness};

use cma_types::resource_access::{
    CredentialContext, CredentialSource, MembershipError, OrganizationRole,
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
            .checked_add(std::time::Duration::from_secs(rules::membership_age_seconds()))
            .map(|limit| (wall_nanos(limit), limit));
        let expires_at = rules::membership_expiry(
            &organization,
            wall_nanos(observed_at),
            observation_limit,
            (wall_nanos(credential_expires_at), credential_expires_at),
        )
        .ok_or(MembershipError::InvalidEvidence)?;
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

    // formal: blocked — Check membership against the current credential and clocks. | Tokio Instant and SystemTime | membership_current checks actual credential and organization identities and the exact signed wall interval. | authorization::membership_has_a_fixed_expiry_and_mutations_need_new_evidence
    pub fn is_current(&self, credential: &CredentialContext, now: SystemTime) -> bool {
        rules::membership_current(MembershipFreshness {
            monotonic_remaining: monotonic_nanos(
                self.monotonic_deadline,
                tokio::time::Instant::now(),
            ),
            retained: &self.credential,
            requested: credential,
            organization: &self.organization,
            observed: wall_nanos(self.observed_at),
            expires: wall_nanos(self.expires_at),
            now: wall_nanos(now),
        })
    }
}

// formal: core — Convert the two Tokio instants into a signed offset and select the earlier instant. | rules::earliest_deadline
pub(crate) fn earliest_monotonic(
    retained: Option<tokio::time::Instant>,
    supplied: tokio::time::Instant,
) -> tokio::time::Instant {
    let retained = retained.map(|clock| (monotonic_nanos(clock, supplied), clock));
    rules::earliest_deadline(retained, (0, supplied))
}

// formal: blocked — Project the signed interval between opaque Tokio clock readings. | Tokio Instant | checked_duration_since and duration_since supply the clock offset for membership_current and earliest_deadline. | authorization::tightening_membership_deadline_never_extends_it
fn monotonic_nanos(clock: tokio::time::Instant, reference: tokio::time::Instant) -> i128 {
    match clock.into_std().checked_duration_since(reference.into_std()) {
        Some(duration) => duration.as_nanos() as i128,
        None => -(reference.duration_since(clock).as_nanos() as i128),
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
    // formal: blocked — Bind eligibility to credential, caller, actor and delegated custody exactly. | SystemTime and SHA-256 | principal_identity checks the actual identity and projected wall time before authorize_principal and delegation_custody check the attributed grant. | authorization::channel_and_delegation_attribution_cannot_become_an_ambient_owner
    pub fn validate_principal(&self) -> bool {
        let request_window = rules::request_bound_expiration(&self.credential_source)
            .map(|expires_at| (wall_nanos(SystemTime::now()), wall_nanos(expires_at)));
        let identity = rules::principal_identity(
            request_window,
            &self.credential,
            &self.caller.subject,
            &self.actor,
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

    #[test]
    fn request_bound_principal_checks_expiry_and_the_actual_credential_fields() {
        let mut value = context();
        value.actor = ResourceActor::Human {
            subject: value.caller.subject.clone(),
        };
        let now = SystemTime::now();
        let future = now + std::time::Duration::from_secs(3600);
        value.credential_source = CredentialSource::RequestBoundRead { expires_at: future };
        assert!(value.validate_principal());
        value.credential_source = CredentialSource::RequestBoundRead { expires_at: now };
        assert!(!value.validate_principal());
        value.credential_source = CredentialSource::RequestBoundRead { expires_at: future };
        value.credential.issuer.clear();
        assert!(!value.validate_principal());
    }
}

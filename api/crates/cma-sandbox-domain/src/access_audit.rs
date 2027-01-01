//! Historical decision evidence. Deserializing this data never creates live
//! membership, a resource decision, credential custody or an execution proof.

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_types::{
    nonblank,
    resource_access::{
        ResourceActor, ResourceAuthorityObservation, ResourceAuthorizationBasis,
        ResourceCapability, ResourceGrantObservation, ResourceOwner, ResourceTarget,
        MAX_ACTIVE_RESOURCE_SHARES, MAX_MEMBERSHIP_AGE,
    },
    SandboxId,
};

mod checks;

#[cfg(verus_keep_ghost)]
include!("access_audit_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ResourceAuthorizationAudit {
    pub target: ResourceTarget,
    pub sandbox_id: SandboxId,
    pub sandbox_created_at: String,
    pub owner: ResourceOwner,
    pub actor: ResourceActor,
    /// Zero records the legacy personal policy with no sidecar.
    pub policy_revision: u64,
    pub capability: ResourceCapability,
    pub captured_at: String,
    /// Each observation identifies exactly which capabilities it supplied.
    /// Overlapping access remains explicit, including independent operator access.
    pub observations: Vec<ResourceAuthorityObservation>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(
    not(verus_keep_ghost),
    error("resource authorization data is inconsistent")
)]
pub struct InvalidResourceAudit;

impl ResourceAuthorizationAudit {
    /// Structural historical validation only. Time passing or membership loss
    /// must not invalidate accepted audit evidence or turn it into permission.
    // formal: core — Validate the complete stored audit using the owner constant converted from Duration to seconds. | access_audit::ResourceAuthorizationAudit::validate_retained
    pub fn validate(&self) -> Result<(), InvalidResourceAudit> {
        self.validate_retained(MAX_MEMBERSHIP_AGE.as_secs())
    }

    /// Validate the recorded evidence against the membership evidence lifetime in whole seconds.
    #[doc(hidden)]
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_validation(self, max_age, result)))]
    pub fn validate_retained(&self, max_age: u64) -> Result<(), InvalidResourceAudit> {
        let header = checks::Header {
            sandbox_present: !self.sandbox_id.as_str().is_empty(),
            created: cma_types::seconds_from_rfc3339(&self.sandbox_created_at),
            captured: cma_types::seconds_from_rfc3339(&self.captured_at),
            revision: self.policy_revision,
            observations: self.observations.len(),
        };
        if !checks::valid_header(header, MAX_ACTIVE_RESOURCE_SHARES) {
            return Err(InvalidResourceAudit);
        }
        let mut observations = Vec::with_capacity(self.observations.len());
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index <= self.observations.len(),
                observations@.len() == index,
                audit_has_header(self),
                forall |i: int| 0 <= i < index ==> #[trigger] audit_observation_facts(
                    &self.observations@[i], self.capability, observations@[i],
                ),
            decreases self.observations.len() - index,
        ))]
        while index < self.observations.len() {
            observations.push(observation_facts(
                &self.observations[index],
                self.capability,
            ));
            index += 1;
        }
        let valid = checks::valid_observations(&observations, self.policy_revision, max_age);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn audit_timestamp_has_one_answer(text: Seq<char>, first: Option<u64>, second: Option<u64>)
                requires
                    cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text), first),
                    cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text), second),
                ensures first == second,
            {}

            proof fn audit_projection_has_one_answer(
                source: &ResourceAuthorityObservation, capability: ResourceCapability,
                first: Observation, second: Observation,
            )
                requires audit_observation_facts(source, capability, first),
                    audit_observation_facts(source, capability, second),
                ensures first == second,
            {
                match (&source.basis, &first.basis, &second.basis) {
                    (
                        ResourceAuthorizationBasis::Organization { observed_at, expires_at, .. },
                        Basis::Organization { start: first_start, end: first_end, .. },
                        Basis::Organization { start: second_start, end: second_end, .. },
                    ) => {
                        audit_timestamp_has_one_answer(observed_at@, *first_start, *second_start);
                        audit_timestamp_has_one_answer(expires_at@, *first_end, *second_end);
                    }
                    _ => {}
                }
            }

            proof fn audit_projected_answer(
                audit: &ResourceAuthorizationAudit, observations: Seq<Observation>, max_age: u64, valid: bool,
            )
                requires
                    observations.len() == audit.observations@.len(),
                    forall |i: int| 0 <= i < observations.len() ==> #[trigger] audit_observation_facts(
                        &audit.observations@[i], audit.capability, observations[i],
                    ),
                    audit_observations(observations, audit.policy_revision, max_age, valid),
                ensures valid == audit_has_evidence(audit, max_age),
            {
                assert forall |i: int| 0 <= i < observations.len() implies
                    #[trigger] audit_evidence_at(audit, i, max_age)
                    == audit_observation(&observations[i], audit.policy_revision, max_age, true) by {
                    let source = &audit.observations@[i];
                    let actual = observations[i];
                    assert(audit_observation_facts(source, audit.capability, actual));
                    if audit_evidence_at(audit, i, max_age) {
                        let witness = choose |facts: Observation|
                            #[trigger] audit_observation_facts(source, audit.capability, facts)
                            && audit_observation(&facts, audit.policy_revision, max_age, true);
                        audit_projection_has_one_answer(source, audit.capability, actual, witness);
                    } else if audit_observation(&actual, audit.policy_revision, max_age, true) {
                        assert(audit_evidence_at(audit, i, max_age));
                    }
                }
                assert forall |i: int| 0 <= i < observations.len() implies
                    (#[trigger] observations[i]).grants_requested_capability
                    == audit.observations@[i].capabilities@.contains(audit.capability) by {
                    assert(audit_observation_facts(&audit.observations@[i], audit.capability, observations[i]));
                }
                let valid_records = forall |i: int| 0 <= i < observations.len()
                    ==> audit_observation(&observations[i], audit.policy_revision, max_age, true);
                let grants = exists |i: int| 0 <= i < observations.len()
                    && (#[trigger] observations[i]).grants_requested_capability;
                assert(valid == (valid_records && grants));
                if valid {
                    assert forall |i: int| 0 <= i < audit.observations@.len() implies
                        #[trigger] audit_evidence_at(audit, i, max_age) by {
                        assert(audit_observation(&observations[i], audit.policy_revision, max_age, true));
                    }
                    let i = choose |i: int| 0 <= i < observations.len()
                        && (#[trigger] observations[i]).grants_requested_capability;
                    assert(audit.observations@[i].capabilities@.contains(audit.capability));
                }
                if audit_has_evidence(audit, max_age) {
                    assert forall |i: int| 0 <= i < observations.len() implies
                        audit_observation(&observations[i], audit.policy_revision, max_age, true) by {
                        assert(audit_evidence_at(audit, i, max_age));
                    }
                    let i = choose |i: int| 0 <= i < audit.observations@.len()
                        && (#[trigger] audit.observations@[i]).capabilities@.contains(audit.capability);
                    assert(observations[i].grants_requested_capability);
                }
            }

            audit_projected_answer(self, observations@, max_age, valid);
        }
        if !valid {
            return Err(InvalidResourceAudit);
        }
        Ok(())
    }
}

/// Project each observed source without mixing its identity, time or share evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_observation_facts(observation, requested, result)))]
#[expect(
    clippy::manual_map,
    reason = "Verus checks both optional share projections"
)]
pub fn observation_facts(
    observation: &ResourceAuthorityObservation,
    requested: ResourceCapability,
) -> checks::Observation {
    use ResourceAuthorizationBasis as Source;

    let mut index = 0;
    let mut grants_requested_capability = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= observation.capabilities.len(),
            grants_requested_capability <==> exists |i: int| 0 <= i < index
                && (#[trigger] observation.capabilities@[i]) == requested,
        decreases observation.capabilities.len() - index,
    ))]
    while !grants_requested_capability && index < observation.capabilities.len() {
        grants_requested_capability = observation.capabilities[index] as u8 == requested as u8;
        index += 1;
    }

    let basis = match &observation.basis {
        Source::PersonalOwner | Source::GlobalOperator => checks::Basis::Independent,
        Source::ExternalBinding {
            binding_id,
            generation,
        } => checks::Basis::Binding {
            id_present: nonblank(binding_id.as_str()),
            generation: *generation,
        },
        Source::ShareRecipient { subject, share } => checks::Basis::Recipient {
            subject_present: nonblank(subject.as_str()),
            share: share_facts(share),
        },
        Source::Organization {
            issuer,
            organization,
            observed_at,
            expires_at,
            share,
            ..
        } => checks::Basis::Organization {
            issuer_present: nonblank(issuer.as_str()),
            organization_present: nonblank(organization.as_str()),
            start: cma_types::seconds_from_rfc3339(observed_at.as_str()),
            end: cma_types::seconds_from_rfc3339(expires_at.as_str()),
            share: match share {
                Some(grant) => Some(share_facts(grant)),
                None => None,
            },
        },
    };
    checks::Observation {
        has_capabilities: !observation.capabilities.is_empty(),
        grants_requested_capability,
        basis,
    }
}

/// Preserve the exact revision and Unicode nonblank status of a retained grant ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_share_facts(share, result)))]
pub fn share_facts(share: &ResourceGrantObservation) -> checks::Share {
    checks::Share {
        id_present: nonblank(share.id.as_str()),
        revision: share.revision,
    }
}

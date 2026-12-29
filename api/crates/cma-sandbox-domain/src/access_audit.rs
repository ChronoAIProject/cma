//! Historical decision evidence. Deserializing this data never creates live
//! membership, a resource decision, credential custody or an execution proof.

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_types::{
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("resource authorization data is inconsistent")]
pub struct InvalidResourceAudit;

impl ResourceAuthorizationAudit {
    /// Structural historical validation only. Time passing or membership loss
    /// must not invalidate accepted audit evidence or turn it into permission.
    // formal: core — Parse the audit header and project the authority observations before validating the exact requested capability. | access_audit::checks::valid_observations
    pub fn validate(&self) -> Result<(), InvalidResourceAudit> {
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
        let observations: Vec<_> = self
            .observations
            .iter()
            .map(|observation| observation_facts(observation, self.capability))
            .collect();
        if !checks::valid_observations(
            &observations,
            self.policy_revision,
            MAX_MEMBERSHIP_AGE.as_secs(),
        ) {
            return Err(InvalidResourceAudit);
        }
        Ok(())
    }
}

// formal: blocked — Project the evidence fields for each authority basis. | audit evidence projection | RFC 3339 parsing, str::trim and slice::contains project stored evidence. valid_observation and valid_observations prove the rules over those facts. Exact field projection is open. | authorization_audit_basis_checks_retained_evidence
fn observation_facts(
    observation: &ResourceAuthorityObservation,
    requested: ResourceCapability,
) -> checks::Observation {
    use ResourceAuthorizationBasis as Source;
    let basis = match &observation.basis {
        Source::PersonalOwner | Source::GlobalOperator => checks::Basis::Independent,
        Source::ExternalBinding {
            binding_id,
            generation,
        } => checks::Basis::Binding {
            id_present: !binding_id.trim().is_empty(),
            generation: *generation,
        },
        Source::ShareRecipient { subject, share } => checks::Basis::Recipient {
            subject_present: !subject.as_str().trim().is_empty(),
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
            issuer_present: !issuer.trim().is_empty(),
            organization_present: !organization.as_str().trim().is_empty(),
            start: cma_types::seconds_from_rfc3339(observed_at),
            end: cma_types::seconds_from_rfc3339(expires_at),
            share: share.as_ref().map(share_facts),
        },
    };
    checks::Observation {
        has_capabilities: !observation.capabilities.is_empty(),
        grants_requested_capability: observation.capabilities.contains(&requested),
        basis,
    }
}

// formal: blocked — Preserve the share revision and whether the supplied ID has content. | audit evidence projection | str::trim supplies ID presence. valid_share proves the revision rule over the projected facts. Exact ID and revision correspondence is open. | authorization_audit_basis_checks_retained_evidence
fn share_facts(share: &ResourceGrantObservation) -> checks::Share {
    checks::Share {
        id_present: !share.id.trim().is_empty(),
        revision: share.revision,
    }
}

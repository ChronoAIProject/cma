//! Historical decision evidence. Deserializing this data never creates live
//! membership, a resource decision, credential custody or an execution proof.

use serde::{Deserialize, Serialize};

use cma_types::{
    resource_access::{
        ResourceActor, ResourceAuthorityObservation, ResourceAuthorizationBasis,
        ResourceCapability, ResourceOwner, ResourceTarget, MAX_ACTIVE_RESOURCE_SHARES,
        MAX_MEMBERSHIP_AGE,
    },
    SandboxId,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    // formal: blocked — Check historical timestamps, revisions, capabilities and evidence kinds. | audit validation | The exact stored inputs and loop are unproved. | authorization_audit_fields_and_refusals
    pub fn validate(&self) -> Result<(), InvalidResourceAudit> {
        let invalid = InvalidResourceAudit;
        if self.sandbox_id.as_str().is_empty()
            || cma_types::seconds_from_rfc3339(&self.sandbox_created_at).is_none()
            || cma_types::seconds_from_rfc3339(&self.captured_at).is_none()
            || self.policy_revision > i64::MAX as u64
            || self.observations.is_empty()
            || self.observations.len() > MAX_ACTIVE_RESOURCE_SHARES + 2
            || !self
                .observations
                .iter()
                .any(|observation| observation.capabilities.contains(&self.capability))
        {
            return Err(invalid);
        }
        for observation in &self.observations {
            if matches!(&observation.basis, ResourceAuthorizationBasis::ExternalBinding { binding_id, generation }
                if binding_id.trim().is_empty() || *generation == 0 || *generation > i64::MAX as u64)
            {
                return Err(invalid);
            }
            if observation.capabilities.is_empty() {
                return Err(invalid);
            }
            if matches!(&observation.basis, ResourceAuthorizationBasis::ShareRecipient { subject, share }
                if subject.as_str().trim().is_empty() || share.id.trim().is_empty()
                    || share.revision == 0 || share.revision > self.policy_revision)
            {
                return Err(invalid);
            }
            if let ResourceAuthorizationBasis::Organization {
                issuer,
                organization,
                observed_at,
                expires_at,
                share,
                ..
            } = &observation.basis
            {
                if issuer.trim().is_empty()
                    || organization.as_str().trim().is_empty()
                    || !cma_types::seconds_from_rfc3339(observed_at)
                        .zip(cma_types::seconds_from_rfc3339(expires_at))
                        .is_some_and(|(start, end)| {
                            end >= start && end - start <= MAX_MEMBERSHIP_AGE.as_secs()
                        })
                    || share.as_ref().is_some_and(|share| {
                        share.id.trim().is_empty()
                            || share.revision == 0
                            || share.revision > self.policy_revision
                    })
                {
                    return Err(invalid);
                }
            }
        }
        Ok(())
    }
}

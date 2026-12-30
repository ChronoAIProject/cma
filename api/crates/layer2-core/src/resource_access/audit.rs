//! Adapt a live resource decision to historical authorization evidence.

use super::*;

pub use cma_sandbox_domain::access_audit::ResourceAuthorizationAudit;
pub use cma_types::resource_access::{
    ResourceAuthorityObservation, ResourceAuthorizationBasis, ResourceGrantObservation,
};

impl From<cma_sandbox_domain::access_audit::InvalidResourceAudit> for ResourceAccessStoreError {
    fn from(_: cma_sandbox_domain::access_audit::InvalidResourceAudit) -> Self {
        Self::Corrupt
    }
}

impl AuthorizedResource {
    pub fn authorization_audit(
        &self,
        actor: &ResourceActor,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<ResourceAuthorizationAudit, ResourceAccessError> {
        cma_access::audit::authorization_audit(&self.decision, actor, target, capability, || {
            let scope = self.snapshot.scope(target)?;
            Ok(cma_access::audit::AuditResource {
                sandbox_id: scope.sandbox_id,
                sandbox_created_at: &self.snapshot.lineage.sandbox.created_at,
                owner: scope.owner,
                policy_revision: self.snapshot.fence().policy_revision,
            })
        })
    }
}

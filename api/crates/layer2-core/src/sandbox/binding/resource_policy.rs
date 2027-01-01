use super::ProviderBinding;
use crate::resource_access::ResourcePolicyRecord;
use crate::sandbox::{store::SandboxStoreError, Sandbox};

pub trait BindingResourcePolicy {
    fn sandbox_resource_policy(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<ResourcePolicyRecord>, SandboxStoreError>;
}

impl BindingResourcePolicy for ProviderBinding {
    /// The authenticated binding manager attests the owner kind after verifying
    /// the creator with the identity service. Persist this evidence with new sandbox admission.
    fn sandbox_resource_policy(
        &self,
        sandbox: &crate::sandbox::Sandbox,
    ) -> Result<
        Option<crate::resource_access::ResourcePolicyRecord>,
        crate::sandbox::store::SandboxStoreError,
    > {
        use crate::resource_access::{
            OrganizationOwnershipEvidence, ResourceActor, ResourcePolicyRecord,
        };
        if self.sandbox_id != sandbox.id || self.owner != sandbox.owner {
            return Err(crate::sandbox::store::SandboxStoreError::Conflict);
        }
        if !self.profile.organization_owned {
            return Ok(None);
        }
        let policy = ResourcePolicyRecord {
            sandbox_id: sandbox.id.clone(),
            sandbox_created_at: sandbox.created_at.clone(),
            owner: self.resource_owner(),
            organization_evidence: Some(OrganizationOwnershipEvidence {
                issuer: "cma:authenticated-provider-binding-manager".into(),
                organization: self.owner.clone(),
                admitted_by: ResourceActor::Api {
                    subject: self.manager.clone(),
                    delegation_id: None,
                },
                verified_at: self.created_at.clone(),
            }),
            revision: 1,
        };
        policy.validate().map_err(|_| {
            crate::sandbox::store::SandboxStoreError::Corrupt(
                "invalid binding ownership evidence".into(),
            )
        })?;
        Ok(Some(policy))
    }
}

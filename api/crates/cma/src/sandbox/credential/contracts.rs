use crate::auth::{persistence::SecretValue, AuthState};
use layer2_core::{sandbox::Sandbox, SandboxId, SubjectId};
use std::time::SystemTime;

pub(crate) use cma_sandbox_ops::credential_material::{
    CredentialCustodyError, CredentialError, CredentialMaterial, CredentialRevocation,
    RetirementAuthorityObservation,
};

#[async_trait::async_trait]
pub(crate) trait SandboxCredentialCustody: Send + Sync {
    #[cfg(test)]
    async fn requires_no_resend(&self, _sandbox: &Sandbox) -> Result<bool, CredentialCustodyError> {
        Ok(false)
    }

    async fn issuance(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<Option<super::CredentialIssuance>, CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }
    #[cfg(test)]
    async fn begin_issuance(
        &self,
        _sandbox: &Sandbox,
        _intent: &super::CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }
    #[cfg(test)]
    async fn accept_issuance(
        &self,
        _sandbox: &Sandbox,
        _intent: &super::CredentialIssuance,
        _material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }
    #[cfg(test)]
    async fn observe_issuance(
        &self,
        _sandbox: &Sandbox,
        _intent: &super::CredentialIssuance,
        _observation: super::IssuanceObservation,
        _now: SystemTime,
    ) -> Result<(), CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }

    /// Retain supplied material only. Managed material requires an issuance intent
    /// and current work authority through `accept_issuance`.
    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError>;
    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError>;
    async fn list(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialCustodyError>;
    #[cfg(test)]
    async fn delete(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<(), CredentialCustodyError>;
    #[cfg(test)]
    async fn queue_revocation(
        &self,
        revocation: CredentialRevocation,
    ) -> Result<(), CredentialCustodyError>;
    async fn revocations(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialRevocation>, CredentialCustodyError>;
    #[cfg(test)]
    async fn delete_revocation(
        &self,
        sandbox_id: &SandboxId,
        provider_key_id: &str,
    ) -> Result<(), CredentialCustodyError>;
}

#[derive(Clone, Copy)]
pub(crate) struct ExpiredApiApproval {
    pub(crate) approved_ms: i64,
    pub(crate) consent_id: Option<Option<[u8; 16]>>,
}

pub(crate) struct MaintenanceOwnerToken {
    pub(crate) value: SecretValue,
    pub(crate) expired_api_approval: Option<ExpiredApiApproval>,
}

#[async_trait::async_trait]
pub(crate) trait OwnerTokenSource: Send + Sync {
    async fn retirement_baseline(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<Option<layer2_core::sandbox::RetirementAuthorityVersion>, CredentialError> {
        Ok(None)
    }
    async fn retirement_token(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.token_for_sandbox(sandbox).await
    }
    async fn retirement_authority_version(
        &self,
        _sandbox: &Sandbox,
        _token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        Ok(None)
    }
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String>;
    async fn maintenance_owner_token(
        &self,
        sandbox: &Sandbox,
        _clock: &(dyn Fn() -> SystemTime + Sync),
    ) -> Result<MaintenanceOwnerToken, CredentialError> {
        Ok(MaintenanceOwnerToken {
            value: self
                .token_for_sandbox(sandbox)
                .await
                .map_err(CredentialError::Unavailable)?
                .ok_or(CredentialError::RenewalApprovalRequired)?,
            expired_api_approval: None,
        })
    }

    async fn require_renewal_scope(
        &self,
        _sandbox: &Sandbox,
        _token: &SecretValue,
        _approval: ExpiredApiApproval,
        _required: &std::collections::BTreeSet<layer2_core::ServiceId>,
    ) -> Result<(), CredentialError> {
        Err(CredentialError::RenewalApprovalRequired)
    }

    async fn token_for_sandbox(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.token_for(&sandbox.owner).await
    }
}

#[async_trait::async_trait]
impl OwnerTokenSource for AuthState {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.delegated_credential_for(owner)
            .await
            .map_err(|error| error.to_string())
    }
}

#[async_trait::async_trait]
pub(crate) trait SandboxCredentialController: Send + Sync {
    fn uses_retirement_reauthorization(&self, _sandbox: &Sandbox) -> bool {
        false
    }

    /// Check authority before any phase that will restore runtime access.
    /// Ordinary credentials retain their existing lifecycle authorization.
    async fn require_lifecycle_restore(&self, _sandbox: &Sandbox) -> Result<(), CredentialError> {
        Ok(())
    }
    #[cfg(test)]
    async fn issue(
        &self,
        sandbox: &Sandbox,
        generation: u64,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError>;
    async fn material(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError>;
    #[cfg(test)]
    async fn custodied(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialError>;
    #[cfg(test)]
    async fn forget(&self, sandbox_id: &SandboxId, generation: u64) -> Result<(), CredentialError>;
    #[cfg(test)]
    async fn forget_provider(
        &self,
        sandbox_id: &SandboxId,
        provider_key_id: &str,
    ) -> Result<(), CredentialError> {
        for material in self.custodied(sandbox_id).await? {
            if material.authority.provider_key_id == provider_key_id {
                self.forget(sandbox_id, material.authority.generation)
                    .await?;
            }
        }
        Ok(())
    }
    async fn revoke(&self, sandbox: &Sandbox, provider_key_id: &str)
        -> Result<(), CredentialError>;
    #[cfg(test)]
    async fn settle_revocations(&self, _sandbox: &Sandbox) -> Result<(), CredentialError> {
        Ok(())
    }
}

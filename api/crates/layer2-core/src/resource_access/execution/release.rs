use super::*;
pub use cma_access::release::OwnedReleasePermit;
use cma_access::release::{self, ReleaseIssuance};

#[async_trait::async_trait]
pub trait ResourceReleaseGate: Send + Sync {
    fn supported(&self) -> bool {
        false
    }
    async fn challenge(
        &self,
        _release: &wire::ReleaseKey,
    ) -> ExecutionResult<wire::ReceiverChallengeV1> {
        Err(ExecutionError::Disabled)
    }
    async fn admit(&self, _permit: OwnedReleasePermit) -> ExecutionResult<()> {
        Err(ExecutionError::Disabled)
    }
    async fn continue_release(&self, _permit: OwnedReleasePermit) -> ExecutionResult<()> {
        Err(ExecutionError::Disabled)
    }
    async fn install_barrier(
        &self,
        _request: &wire::BarrierRequestV1,
    ) -> ExecutionResult<wire::BarrierReceiptV1> {
        Err(ExecutionError::Disabled)
    }
    async fn close(
        &self,
        _request: &wire::BarrierRequestV1,
    ) -> ExecutionResult<wire::ReleaseReceiptV1> {
        Err(ExecutionError::Disabled)
    }
    async fn receipt(
        &self,
        _request: &wire::BarrierRequestV1,
    ) -> ExecutionResult<Option<wire::ReleaseReceiptV1>> {
        Err(ExecutionError::Disabled)
    }
}

#[derive(Default)]
pub struct UnsupportedReleaseGate;
impl ResourceReleaseGate for UnsupportedReleaseGate {}

impl ResourceExecutionCoordinator {
    pub async fn register_release(
        &self,
        authority: &ExecutionAuthority,
        release: &wire::ReleaseKey,
    ) -> ExecutionResult<ExecutionRecordV1> {
        self.policy.require_admitting(authority)?;
        authority.validate_live().await?;
        if !matches!(
            capability(authority.capability)?,
            wire::ProtectedCapability::ReadDetails
                | wire::ProtectedCapability::ReadHistory
                | wire::ProtectedCapability::ReadArtifacts
                | wire::ProtectedCapability::ReadFiles
        ) {
            return Err(ExecutionError::AuthorityChanged);
        }
        self.policy
            .store
            .register(
                authority,
                &wire::MemberKey::Release {
                    release: release.clone(),
                },
            )
            .await
    }

    pub async fn issue_release(
        &self,
        authority: &ExecutionAuthority,
        permit: &wire::ReleasePermitV1,
    ) -> ExecutionResult<OwnedReleasePermit> {
        release::issue_release(self, authority, permit).await
    }
}

impl ExecutionRecordV1 {
    pub fn set_release(&mut self, permit: &wire::ReleasePermitV1) -> ExecutionResult<()> {
        self.validate()?;
        permit.validate()?;
        if self.barrier.is_some() || self.completion.is_some() {
            return Err(ExecutionError::AuthorityChanged);
        }
        let mut candidate = self.clone();
        match &self.permit {
            Some(MemberPermitV1::Release { permit: old }) => {
                if old == permit {
                    return Ok(());
                }
                permit.validate_after(old)?;
            }
            None if permit.sequence.get() == 1 => {}
            _ => return Err(ExecutionError::EvidenceMismatch),
        }
        candidate.permit = Some(MemberPermitV1::Release {
            permit: permit.clone(),
        });
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }
}

#[async_trait::async_trait]
impl ReleaseIssuance for ResourceExecutionCoordinator {
    type Authority = ExecutionAuthority;

    fn require_admitting(&self, authority: &Self::Authority) -> ExecutionResult<()> {
        self.policy.require_admitting(authority)
    }

    async fn validate_live(&self, authority: &Self::Authority) -> ExecutionResult<()> {
        authority.validate_live().await
    }

    fn basis<'a>(&self, authority: &'a Self::Authority) -> &'a wire::ExecutionBasisV1 {
        authority.basis()
    }

    async fn issue(
        &self,
        authority: &Self::Authority,
        permit: &wire::ReleasePermitV1,
    ) -> ExecutionResult<wire::ReleasePermitV1> {
        self.policy.store.issue_release(authority, permit).await
    }
}

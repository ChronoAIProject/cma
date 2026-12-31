use layer2_core::agent_ownership::execution_authority;
use layer3_adapter::wire::v4::RuntimeIdentity;

use super::*;
use cma_operation_runner::fenced_timeout::QuiescenceTarget;

impl AgentStartupWrites {
    pub(crate) async fn pin_fixture_startup_open(
        &self,
        claim: &AgentStartupClaim,
        payload: &OpenAgentCompletePayload,
    ) -> Result<(), SandboxStoreError> {
        let operation = AgentOperationClaim::from_startup(claim.clone())?;
        let context = &operation.context;
        let QuiescenceTarget::AgentSlot { boot_id, .. } = &context.quiescence_target else {
            return Err(SandboxStoreError::Conflict);
        };
        let provenance = MutationProvenance {
            originating_fence: context.lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: context.sandbox_id.to_string(),
                generation: context.runtime_generation,
                home_identity: operation.home_identity,
                boot_id: boot_id.clone(),
            },
            workspace_id: Some(operation.workspace_id.to_string()),
        };
        let authority = execution_authority().ok_or(SandboxStoreError::Conflict)?;
        let current = || authority.is_current();
        let scoped = self.scope(claim, &current);
        let confirmed = scoped
            .pin_open_payload(context, payload, &provenance, None)
            .await?;
        match confirmed {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => Ok(()),
            Confirmed::StaleFence | Confirmed::Superseded => Err(SandboxStoreError::Conflict),
        }
    }
}

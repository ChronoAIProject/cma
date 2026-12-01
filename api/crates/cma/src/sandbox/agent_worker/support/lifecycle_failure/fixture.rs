use layer2_core::agent_ownership::execution_authority;
use layer3_adapter::wire::v4::RuntimeIdentity;

use super::*;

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
        match self
            .scope(claim, &current)
            .pin_open_payload(context, payload, &provenance)
            .await?
        {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => Ok(()),
            Confirmed::StaleFence | Confirmed::Superseded => Err(SandboxStoreError::Conflict),
        }
    }

    pub(in crate::sandbox) async fn reconcile_open_for_test(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
        mut witness: Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        witness.insert("op_lease.phase", "executing");
        ScopedTimeout {
            writes: self,
            claim,
            scope_is_current,
            startup_hold: std::sync::OnceLock::new(),
        }
        .reconcile_update(context, witness)
        .await
    }
}

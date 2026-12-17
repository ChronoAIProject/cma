use super::*;

#[async_trait::async_trait]
impl AgentStartupWriteCustody
    for crate::store::agent_log_segments::startup_failure::MongoAgentStartupCustody
{
    async fn reserve_startup_purge(
        &self,
        claim: &AgentStartupClaim,
        rollback: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError> {
        self.reserve_startup_purge(claim, rollback, scope_is_current)
            .await
            .map(|reserved| {
                reserved.map(|reserved| AgentPurgePlan {
                    authority_fence: reserved.authority_fence,
                    provenance: reserved.provenance,
                    open_payload_sha256: reserved.open_payload_sha256,
                })
            })
    }

    async fn publish_open_notice(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        notice: layer3_adapter::wire::v4::OpenAgentSignInNotice,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.publish_open_notice(claim, context, notice, scope_is_current)
            .await
    }

    async fn schedule_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        retry_not_before_ms: i64,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.schedule_startup_hold(claim, context, retry_not_before_ms, scope_is_current)
            .await
    }

    async fn publish_failed_startup(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        proof: &StartupRollbackProof,
        cause: RollbackCause,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.publish_failed_startup(claim, context, proof, cause, scope_is_current)
            .await
    }
}

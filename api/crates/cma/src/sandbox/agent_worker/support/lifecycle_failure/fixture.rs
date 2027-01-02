use super::*;

impl AgentStartupWrites {
    pub(in crate::sandbox) async fn reconcile_open_for_test(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
        mut witness: Document,
        operation_time: Option<mongodb::bson::Timestamp>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        witness.insert("op_lease.phase", "executing");
        ScopedTimeout {
            writes: self,
            claim,
            scope_is_current,
            startup_hold: std::sync::OnceLock::new(),
            startup_skill_failure: std::sync::OnceLock::new(),
            worktree_refusal: std::sync::OnceLock::new(),
        }
        .reconcile_update(context, witness, operation_time)
        .await
    }
}

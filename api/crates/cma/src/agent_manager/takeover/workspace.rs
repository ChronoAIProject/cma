use super::*;

impl DurableSandboxReceiverCustody {
    pub(super) async fn confirm_workspace(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        if !scope_contains(scope, &sandbox.id) {
            return Ok(None);
        }
        let deadline = Instant::now() + CONFIRMATION_BUDGET;
        match sandbox.status {
            SandboxStatus::Active => {
                let observed_epoch =
                    tokio::time::timeout_at(deadline, self.store.active_receiver_epoch(sandbox))
                        .await
                        .map_err(|_| custody_timeout())??;
                self.confirm(
                    scope,
                    CustodyRequest::Active {
                        sandbox,
                        observed_epoch,
                        purpose: ActiveReceiverPurpose::Workspace,
                    },
                    deadline,
                )
                .await
            }
            SandboxStatus::Provisioning => {
                let Some(ctx) = self.executing_create(sandbox, deadline).await? else {
                    return Ok(None);
                };
                if self
                    .undispatched_create(scope, &ctx, deadline)
                    .await?
                    .is_some()
                {
                    return Ok(None);
                }
                self.confirm(scope, CustodyRequest::Operation(&ctx), deadline)
                    .await
            }
            _ => Ok(None),
        }
    }

    /// The admitted Create operation executing on this Provisioning parent.
    /// A successor, rollback or other operation never lends its owner.
    async fn executing_create(
        &self,
        sandbox: &Sandbox,
        deadline: Instant,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        let Some(pinned) = sandbox.operation_lease().filter(|lease| {
            matches!(
                lease.op_kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            ) && lease.phase == OpExecPhase::Executing
        }) else {
            return Ok(None);
        };
        Ok(
            tokio::time::timeout_at(deadline, self.store.admitted_operation(sandbox))
                .await
                .map_err(|_| custody_timeout())??
                .filter(|ctx| {
                    ctx.sandbox_id == sandbox.id
                        && ctx.lease.op_id == pinned.op_id
                        && ctx.lease.op_kind == pinned.op_kind
                        && ctx.lease.op_fence == pinned.op_fence
                        && ctx.lease.phase == pinned.phase
                        && ctx.lease.owner_member == pinned.owner_member
                }),
        )
    }
}

#[cfg(test)]
#[path = "workspace_mongo_tests.rs"]
mod mongo_tests;

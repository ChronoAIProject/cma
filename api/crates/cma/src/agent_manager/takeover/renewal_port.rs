//! Workspace receivers of the legacy record, renewed by the Runner's custody.
use super::*;
use cma_operation_runner::receiver::custody::renewal as runner;

/// The installed custody renews the receivers it confirmed.
#[async_trait::async_trait]
impl runner::ReceiverRenewal<Sandbox> for dyn WorkspaceReceiverCustody + '_ {
    type Error = SandboxStoreError;

    // formal: no decision — Forward the exact scope, receiver and previous deadline to the installed custody.
    async fn renew_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.renew_workspace_receiver(scope, receiver, previous)
            .await
    }
}

impl DurableSandboxReceiverCustody {
    // formal: no decision — Confirm the Workspace receiver through the Runner's custody.
    pub(super) async fn confirm_renewable_workspace(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        runner::confirm_renewable_workspace(
            self,
            scope,
            sandbox,
            TakeoverParent,
            Self::active_receiver_epoch,
            Self::admitted_operation,
            Self::undispatched_create,
        )
        .await
    }

    // formal: no decision — Renew the pinned receiver through the Runner's custody.
    pub(super) async fn renew(
        &self,
        scope: &WorkScope<'_>,
        renewable: &RenewableSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        runner::renew(self, scope, renewable, previous).await
    }

    // formal: no decision — Renew the operation's receiver through the Runner's custody.
    pub(super) async fn renew_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        runner::renew_operation(self, scope, claim, receiver, previous).await
    }
}

#[cfg(test)]
#[path = "renewal_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "renewal_tests.rs"]
mod tests;

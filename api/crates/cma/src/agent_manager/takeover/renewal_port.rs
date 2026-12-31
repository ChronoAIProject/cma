//! Workspace receivers of the legacy record, renewed by the Runner's custody.
use super::*;
use cma_operation_runner::receiver::custody::renewal::{self as runner, WorkspaceReceiverRenewal};
#[cfg(test)]
use cma_operation_runner::receiver::custody::renewal::{PinnedCustody, ReceiverPin};

impl WorkspaceReceiverRenewal<Sandbox> for dyn WorkspaceReceiverCustody + '_ {
    type Error = SandboxStoreError;

    // formal: no decision — Renew through the custody that confirmed the receiver.
    async fn renew_pinned(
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
        runner::confirm_renewable_workspace(self, scope, sandbox).await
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

/// A receiver pinned to its own acknowledged owner on `parent`, for test
/// custody without durable grants. Its renewal is that custody's own.
#[cfg(test)]
pub(crate) trait PinnedForTest {
    fn pinned_for_tests(
        receiver: ConfirmedSandboxReceiver,
        parent: &Sandbox,
        placement_revision: u64,
    ) -> Self;
}

#[cfg(test)]
impl PinnedForTest for RenewableSandboxReceiver {
    fn pinned_for_tests(
        receiver: ConfirmedSandboxReceiver,
        parent: &Sandbox,
        placement_revision: u64,
    ) -> Self {
        let owner = &receiver.acknowledgement.owner;
        let target = ReceiverTarget {
            handle: receiver.handle.clone(),
            runtime: owner.runtime.clone(),
            member: owner.instance_id.clone(),
            epoch: owner.epoch,
        };
        Self {
            pin: ReceiverPin {
                sandbox: parent.id.clone(),
                parent: parent.clone(),
                custody: PinnedCustody::Active(ActiveReceiverPurpose::Workspace),
                target,
                write_fence: 0,
                placement_revision,
            },
            receiver,
        }
    }
}

#[cfg(test)]
#[path = "renewal_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "renewal_tests.rs"]
mod tests;

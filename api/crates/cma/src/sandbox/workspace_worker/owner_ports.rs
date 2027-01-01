//! Present the confirmed Sandbox owner on Workspace mutations.
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::RenewableSandboxReceiver;
use crate::sandbox::worker::WorkspaceReceiverCustody;
use cma_sandbox_ops::workspace_worker::receiver_owner::{
    confirm_workspace_owner, ObservedWorkspaceReceiver, WorkspaceCustodyRead, WorkspaceOwner,
};

/// Multi-replica custody of the Sandbox receiver used by Workspace mutations.
pub(super) struct WorkspaceSandboxReceiver {
    custody: Arc<dyn WorkspaceReceiverCustody>,
    routing: DispatchRouting,
}

impl WorkspaceWorker {
    /// Multi-replica runtimes admit Workspace mutations only from the Sandbox
    /// owner they acknowledged. Install the custody that confirms that owner.
    pub(crate) fn install_sandbox_receiver(
        &self,
        custody: Arc<dyn WorkspaceReceiverCustody>,
        routing: DispatchRouting,
    ) -> Result<(), SandboxStoreError> {
        self.sandbox_receiver
            .set(WorkspaceSandboxReceiver { custody, routing })
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "Workspace Sandbox receiver is already registered",
                )
            })
    }

    /// Confirm the Sandbox owner immediately before one Workspace mutation.
    /// `None` when custody is installed but unconfirmed: the caller sends
    /// nothing and retries. Only a worker without installed custody sends
    /// unowned.
    // formal: blocked — Present the original receiver with its matching custody and routing, or use the proved unowned route. | CMA renewable receiver and routing | confirm_workspace_owner | owner::tests::bootstrapped_parents_confirm_and_present_the_sandbox_owner
    pub(super) async fn sandbox_owner(
        &self,
        parent: &Sandbox,
        runtime: &RuntimeHandle,
    ) -> Option<SandboxOwnerAuthority> {
        match confirm_workspace_owner(
            self.sandbox_receiver.get(),
            parent,
            runtime,
            |receiver| read_workspace_owner(receiver, parent),
            tokio::time::Instant::now,
        )
        .await
        {
            WorkspaceOwner::Unowned => Some(SandboxOwnerAuthority::Unowned),
            WorkspaceOwner::Refused => None,
            WorkspaceOwner::Confirmed(receiver, confirmed) => Some(
                SandboxOwnerAuthority::Renewing(Box::new(RenewingSandboxOwner {
                    receiver: confirmed,
                    custody: receiver.custody.clone(),
                    routing: receiver.routing.clone(),
                })),
            ),
        }
    }
}

/// The owner one Workspace mutation presents.
pub(super) enum SandboxOwnerAuthority {
    /// A single-replica worker has no Sandbox receiver custody.
    Unowned,
    /// The receiver confirmed immediately before this mutation and renewed at
    /// its pinned epoch while the mutation runs.
    Renewing(Box<RenewingSandboxOwner>),
}

/// A confirmed receiver and the custody that renews it.
pub(super) struct RenewingSandboxOwner {
    receiver: RenewableSandboxReceiver,
    custody: Arc<dyn WorkspaceReceiverCustody>,
    routing: DispatchRouting,
}

impl RenewingSandboxOwner {
    /// Renew under the placement the receiver was confirmed under. A renewal
    /// that is lost, not proved, unavailable or under another placement ends
    /// the attempt without accepting a reply.
    async fn send<F: Future>(&self, runtime: &RuntimeHandle, effect: F) -> Option<F::Output> {
        self.receiver
            .send_placed(self.custody.as_ref(), &self.routing, runtime, effect)
            .await
    }
}

impl SandboxOwnerAuthority {
    /// Send `effect` as this owner. A confirmed owner bounds the whole send by
    /// its acknowledged and renewed receiver lease; `None` means nothing
    /// further is sent.
    pub(super) async fn send<F: Future>(
        &self,
        runtime: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output> {
        match self {
            Self::Unowned => Some(effect.await),
            Self::Renewing(owner) => owner.send(runtime, effect).await,
        }
    }
}

/// Installed custody that could not confirm the owner; nothing was sent.
pub(super) fn custody_unconfirmed() -> WorkerFailure {
    WorkerFailure::custody_deferred("Sandbox receiver custody is unconfirmed")
}

/// The reply a send abandoned at its receiver lease is reported as. Retryable:
/// recovery settles any effect already committed under its original operation.
pub(super) fn owner_lease_passed() -> layer3_adapter::AdapterError {
    layer3_adapter::AdapterError::Unavailable(
        "the confirmed Sandbox owner lease passed before the Workspace reply".into(),
    )
}

// formal: blocked — Observe the live placement and bind its original scope to the receiver confirmation. | CMA DispatchRouting and Store | confirm_workspace_owner | owner::tests::bootstrapped_parents_confirm_and_present_the_sandbox_owner
async fn read_workspace_owner(
    receiver: &WorkspaceSandboxReceiver,
    parent: &Sandbox,
) -> WorkspaceCustodyRead<RenewableSandboxReceiver, SandboxStoreError> {
    let Some(view) = receiver.routing.snapshot(tokio::time::Instant::now()) else {
        return WorkspaceCustodyRead::RoutingUnavailable;
    };
    let Some(scope) = view.work_scope() else {
        return WorkspaceCustodyRead::WorkScopeUnavailable;
    };
    let result = receiver
        .custody
        .confirm_renewable_workspace_receiver(&scope, parent)
        .await;
    WorkspaceCustodyRead::Confirmed(result.map(|observation| {
        observation.map(|receiver| ObservedWorkspaceReceiver {
            handle: receiver.receiver.handle.clone(),
            valid_until: receiver.receiver.valid_until,
            receiver,
        })
    }))
}

#[cfg(test)]
async fn confirm_sandbox_owner(
    receiver: &WorkspaceSandboxReceiver,
    parent: &Sandbox,
    runtime: &RuntimeHandle,
) -> Option<RenewableSandboxReceiver> {
    match confirm_workspace_owner(
        Some(receiver),
        parent,
        runtime,
        |receiver| read_workspace_owner(receiver, parent),
        tokio::time::Instant::now,
    )
    .await
    {
        WorkspaceOwner::Confirmed(_, receiver) => Some(receiver),
        WorkspaceOwner::Unowned | WorkspaceOwner::Refused => None,
    }
}

#[cfg(test)]
#[path = "owner_tests.rs"]
mod tests;

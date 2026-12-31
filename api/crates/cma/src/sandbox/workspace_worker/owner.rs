//! Present the confirmed Sandbox owner on Workspace mutations.
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{renew_workspace, RenewableSandboxReceiver};
use crate::sandbox::worker::WorkspaceReceiverCustody;
use cma_sandbox_ops::workspace_worker::receiver_rules::{
    workspace_receiver_handle_matches, workspace_receiver_lease_live,
    workspace_receiver_parent_allowed,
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
    pub(super) async fn sandbox_owner(
        &self,
        parent: &Sandbox,
        runtime: &RuntimeHandle,
    ) -> Option<SandboxOwnerAuthority> {
        match self.sandbox_receiver.get() {
            None => Some(SandboxOwnerAuthority::Unowned),
            Some(receiver) => {
                let confirmed = confirm_sandbox_owner(receiver, parent, runtime).await?;
                Some(SandboxOwnerAuthority::Renewing(Box::new(
                    RenewingSandboxOwner {
                        receiver: confirmed,
                        custody: receiver.custody.clone(),
                        routing: receiver.routing.clone(),
                    },
                )))
            }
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
            .send_placed(
                self.custody.as_ref(),
                renew_workspace,
                &self.routing,
                runtime,
                effect,
            )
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

async fn confirm_sandbox_owner(
    receiver: &WorkspaceSandboxReceiver,
    parent: &Sandbox,
    runtime: &RuntimeHandle,
) -> Option<RenewableSandboxReceiver> {
    // An Active Sandbox has an independent receiver grant; a profile Workspace
    // of a Provisioning Sandbox uses its Create operation's receiver. No other
    // parent is bootstrapped for Workspace mutations.
    if !workspace_receiver_parent_allowed(parent.status.as_str()) {
        tracing::warn!(sandbox_id = %parent.id, status = ?parent.status, reason = "parent_status_not_bootstrapped", "Workspace Sandbox receiver custody unconfirmed");
        return None;
    }
    let Some(view) = receiver.routing.snapshot(tokio::time::Instant::now()) else {
        tracing::warn!(sandbox_id = %parent.id, reason = "routing_snapshot_unavailable", "Workspace Sandbox receiver custody unconfirmed");
        return None;
    };
    let Some(scope) = view.work_scope() else {
        tracing::warn!(sandbox_id = %parent.id, reason = "routing_work_scope_unavailable", "Workspace Sandbox receiver custody unconfirmed");
        return None;
    };
    let confirmed = match receiver
        .custody
        .confirm_renewable_workspace_receiver(&scope, parent)
        .await
    {
        Ok(Some(confirmed)) => confirmed,
        Ok(None) => {
            tracing::warn!(sandbox_id = %parent.id, status = ?parent.status, reason = "custody_not_confirmed", "Workspace Sandbox receiver custody unconfirmed");
            return None;
        }
        Err(error) => {
            tracing::warn!(
                sandbox_id = %parent.id,
                %error,
                "Workspace Sandbox receiver custody was unavailable"
            );
            return None;
        }
    };
    if workspace_receiver_handle_matches(runtime.as_str(), confirmed.receiver().handle.as_str())
        && workspace_receiver_lease_live(
            tokio::time::Instant::now().cmp(&confirmed.receiver().valid_until),
        )
    {
        Some(confirmed)
    } else {
        tracing::warn!(sandbox_id = %parent.id, reason = "confirmed_handle_mismatch_or_expired", "Workspace Sandbox receiver custody unconfirmed");
        None
    }
}

#[cfg(test)]
#[path = "owner_tests.rs"]
mod tests;

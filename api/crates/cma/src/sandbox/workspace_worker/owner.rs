//! Present the confirmed Sandbox owner on Workspace mutations.
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::ConfirmedSandboxReceiver;
use crate::sandbox::worker::WorkspaceReceiverCustody;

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
    ) -> Result<Option<SandboxOwnerAuthority>, SandboxStoreError> {
        match self.sandbox_receiver.get() {
            None => Ok(Some(SandboxOwnerAuthority::Unowned)),
            Some(receiver) => Ok(confirm_sandbox_owner(receiver, parent, runtime)
                .await?
                .map(|confirmed| SandboxOwnerAuthority::Confirmed(Box::new(confirmed)))),
        }
    }
}

/// The owner one Workspace mutation presents.
pub(super) enum SandboxOwnerAuthority {
    /// A single-replica worker has no Sandbox receiver custody.
    Unowned,
    Confirmed(Box<ConfirmedSandboxReceiver>),
}

impl SandboxOwnerAuthority {
    pub(super) async fn send<F: Future>(
        &self,
        runtime: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output> {
        match self {
            Self::Unowned => Some(effect.await),
            Self::Confirmed(owner) => owner.send(runtime, effect).await,
        }
    }
}

/// Installed custody that could not confirm the owner; nothing was sent.
pub(super) fn custody_unconfirmed() -> WorkerFailure {
    WorkerFailure::custody_deferred("Sandbox receiver custody is unconfirmed")
}

/// Refuse sending with an acknowledgement for another runtime.
pub(super) fn owner_mismatch() -> layer3_adapter::AdapterError {
    layer3_adapter::AdapterError::Unavailable(
        "the confirmed Sandbox owner belongs to another runtime".into(),
    )
}

async fn confirm_sandbox_owner(
    receiver: &WorkspaceSandboxReceiver,
    parent: &Sandbox,
    runtime: &RuntimeHandle,
) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
    // An Active Sandbox has an independent receiver grant; a profile Workspace
    // of a Provisioning Sandbox uses its Create operation's receiver. No other
    // parent is bootstrapped for Workspace mutations.
    if !matches!(
        parent.status,
        SandboxStatus::Active | SandboxStatus::Provisioning
    ) {
        tracing::warn!(sandbox_id = %parent.id, status = ?parent.status, reason = "parent_status_not_bootstrapped", "Workspace Sandbox receiver custody unconfirmed");
        return Ok(None);
    }
    let Some(view) = receiver.routing.snapshot(tokio::time::Instant::now()) else {
        tracing::warn!(sandbox_id = %parent.id, reason = "routing_snapshot_unavailable", "Workspace Sandbox receiver custody unconfirmed");
        return Ok(None);
    };
    let Some(scope) = view.work_scope() else {
        tracing::warn!(sandbox_id = %parent.id, reason = "routing_work_scope_unavailable", "Workspace Sandbox receiver custody unconfirmed");
        return Ok(None);
    };
    let confirmed = match receiver
        .custody
        .confirm_workspace_receiver(&scope, parent)
        .await
    {
        Ok(Some(confirmed)) => confirmed,
        Ok(None) => {
            tracing::warn!(sandbox_id = %parent.id, status = ?parent.status, reason = "custody_not_confirmed", "Workspace Sandbox receiver custody unconfirmed");
            return Ok(None);
        }
        Err(error @ SandboxStoreError::SandboxReceiverContractMismatch) => return Err(error),
        Err(error) => {
            tracing::warn!(
                sandbox_id = %parent.id,
                %error,
                "Workspace Sandbox receiver custody was unavailable"
            );
            return Ok(None);
        }
    };
    if confirmed.handle == *runtime {
        Ok(Some(confirmed))
    } else {
        tracing::warn!(sandbox_id = %parent.id, reason = "confirmed_handle_mismatch", "Workspace Sandbox receiver custody unconfirmed");
        Ok(None)
    }
}

#[cfg(test)]
#[path = "owner_tests.rs"]
mod tests;

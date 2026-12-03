//! Present the confirmed Active Sandbox owner on Workspace mutations.
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::SandboxReceiverCustody;
use layer3_adapter::hosted::with_acknowledged_sandbox_owner;
use layer3_adapter::owner_protocol::SandboxOwnerAcknowledgement;

/// Multi-replica custody of the Active receiver used by Workspace mutations.
pub(super) struct WorkspaceSandboxReceiver {
    custody: Arc<dyn SandboxReceiverCustody>,
    routing: DispatchRouting,
}

impl WorkspaceWorker {
    /// Multi-replica runtimes admit Workspace mutations only from the Sandbox
    /// owner they acknowledged. Install the custody that confirms that owner.
    pub(crate) fn install_sandbox_receiver(
        &self,
        custody: Arc<dyn SandboxReceiverCustody>,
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

    /// Run one Workspace mutation as the Active Sandbox owner, confirmed
    /// immediately before the send. Without confirmed custody the mutation is
    /// sent as before, and a runtime that requires an owner refuses it.
    pub(super) async fn as_sandbox_owner<F: Future>(
        &self,
        parent: &Sandbox,
        runtime: &RuntimeHandle,
        effect: F,
    ) -> F::Output {
        send_as_sandbox_owner(self.sandbox_receiver.get(), parent, runtime, effect).await
    }
}

async fn send_as_sandbox_owner<F: Future>(
    receiver: Option<&WorkspaceSandboxReceiver>,
    parent: &Sandbox,
    runtime: &RuntimeHandle,
    effect: F,
) -> F::Output {
    let confirmed = match receiver {
        Some(receiver) => confirm_sandbox_owner(receiver, parent, runtime).await,
        None => None,
    };
    match confirmed {
        Some(acknowledgement) => {
            with_acknowledged_sandbox_owner(runtime, &acknowledgement, effect).await
        }
        None => effect.await,
    }
}

async fn confirm_sandbox_owner(
    receiver: &WorkspaceSandboxReceiver,
    parent: &Sandbox,
    runtime: &RuntimeHandle,
) -> Option<SandboxOwnerAcknowledgement> {
    // An Active Sandbox has an independent receiver grant; a profile Workspace
    // of a Provisioning Sandbox uses its Create operation's receiver. No other
    // parent is bootstrapped for Workspace mutations.
    if !matches!(
        parent.status,
        SandboxStatus::Active | SandboxStatus::Provisioning
    ) {
        return None;
    }
    let view = receiver.routing.snapshot(tokio::time::Instant::now())?;
    let scope = view.work_scope()?;
    let confirmed = match receiver
        .custody
        .confirm_workspace_receiver(&scope, parent)
        .await
    {
        Ok(confirmed) => confirmed?,
        Err(error) => {
            tracing::warn!(
                sandbox_id = %parent.id,
                %error,
                "Workspace Sandbox receiver custody was unavailable"
            );
            return None;
        }
    };
    (confirmed.handle == *runtime && tokio::time::Instant::now() < confirmed.valid_until)
        .then_some(confirmed.acknowledgement)
}

#[cfg(test)]
#[path = "owner_tests.rs"]
mod tests;

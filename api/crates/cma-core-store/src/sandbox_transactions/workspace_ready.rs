use super::{ApplyError, SandboxStoreError};
use crate::CoreStore;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace, WorkspaceStatus};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

impl CoreStore {
    // formal: open — Check the Workspace preparation and exact parent before publishing Ready. | checks::sandbox_transaction_guards::workspace_ready_requires_its_parent
    pub async fn check_workspace_ready_parent(
        &self,
        session: &mut ClientSession,
        current: &Workspace,
        next: &Workspace,
        read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<(), ApplyError> {
        if next.status != WorkspaceStatus::Ready {
            return Ok(());
        }
        if current.status != WorkspaceStatus::Preparing
            || current.owner != next.owner
            || current.sandbox_id != next.sandbox_id
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let document = self
            .sandboxes()
            .find_one(doc! { "_id": current.sandbox_id.as_str() })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let parent = read_sandbox(&document).map_err(ApplyError::Domain)?;
        if parent.owner != current.owner
            || (parent.status != SandboxStatus::Active
                && !current.profile_bootstrap_is_ready(&parent))
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        // The Ready event updates this same Sandbox's event head in this transaction.
        // If retirement commits first, that write conflicts and retries reread the parent.
        Ok(())
    }
}

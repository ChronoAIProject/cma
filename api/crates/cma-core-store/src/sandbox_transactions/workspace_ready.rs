use super::{ApplyError, SandboxStoreError};
use crate::sandbox_transaction_validation::rules::{
    workspace_ready_parent, workspace_ready_transition, ReadyParent, ReadyWorkspace, ReadyWrite,
};
use crate::CoreStore;
use layer2_core::sandbox::{store::WorkspaceWorkerPolicy as _, Sandbox, Workspace};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

impl CoreStore {
    // formal: core — Publish Ready only from the prepared Workspace and under its own usable parent. | MongoDB driver session and the caller's record decoder | Also decided by sandbox_transaction_validation::rules::workspace_ready_transition, which chooses whether the parent is read. For a parent that is not Active, cma_sandbox_domain::workspace_bootstrap::workspace_bootstrap_allows decides on the stored fields that Layer 2 passes. | sandbox_transaction_validation::rules::workspace_ready_parent
    pub async fn check_workspace_ready_parent(
        &self,
        session: &mut ClientSession,
        current: &Workspace,
        next: &Workspace,
        read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<(), ApplyError> {
        let current_fields = ReadyWorkspace {
            status: current.status,
            owner: current.owner.as_str(),
            sandbox_id: current.sandbox_id.as_str(),
        };
        let next_fields = ReadyWorkspace {
            status: next.status,
            owner: next.owner.as_str(),
            sandbox_id: next.sandbox_id.as_str(),
        };
        let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
        let sandbox_id = match workspace_ready_transition(&current_fields, &next_fields) {
            ReadyWrite::Skip => return Ok(()),
            ReadyWrite::Refuse => return Err(conflict()),
            ReadyWrite::ReadParent { sandbox_id } => sandbox_id,
        };
        let document = self
            .sandboxes()
            .find_one(doc! { "_id": sandbox_id })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let parent = read_sandbox(&document).map_err(ApplyError::Domain)?;
        match workspace_ready_parent(current_fields.owner, parent.owner.as_str(), parent.status) {
            ReadyParent::Refuse => return Err(conflict()),
            ReadyParent::Active => {}
            ReadyParent::CheckBootstrap => {
                if !current.profile_bootstrap_is_ready(&parent) {
                    return Err(conflict());
                }
            }
        }
        // The Ready event updates this same Sandbox's event head in this transaction.
        // If retirement commits first, that write conflicts and retries reread the parent.
        Ok(())
    }
}

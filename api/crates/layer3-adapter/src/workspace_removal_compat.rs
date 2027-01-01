pub use cma_sandbox_contract::workspace_removal::{
    same_runtime_writer, WorkspaceRemovalObservation, WorkspaceRemovalOutcome,
    WorkspaceRemovalRequest, WorkspaceRemovalSupport, WORKSPACE_REMOVAL_PROTOCOL,
};

#[cfg(test)]
use crate::{RuntimeStatus, WorkspaceRemoveReceipt, WorkspaceRemoveRequest};

#[cfg(test)]
#[path = "workspace_removal_tests.rs"]
mod tests;

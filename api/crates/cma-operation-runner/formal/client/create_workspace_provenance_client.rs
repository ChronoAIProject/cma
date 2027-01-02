use cma_operation_runner::fenced_timeout::{create_workspace_provenance::*, create_workspace_runtime::WorkspaceMutationTarget};
use vstd::prelude::*;

verus! {

pub fn check_workspace_provenance() {
    let conflict = workspace_provenance::<u64,u64>(WorkspaceMutationTarget::Conflict);
    let not_ready = workspace_provenance::<u64,u64>(WorkspaceMutationTarget::NotReady);
    let missing = workspace_provenance::<u64,u64>(WorkspaceMutationTarget::Target { sandbox: "sandbox", generation: 7, boot: "boot", home: None, originating_fence: 3 });
    let corrupt = workspace_provenance::<u64,u64>(WorkspaceMutationTarget::Target { sandbox: "sandbox", generation: 7, boot: "boot", home: Some(Err(19)), originating_fence: 3 });
    let good = workspace_provenance::<u64,u64>(WorkspaceMutationTarget::Target { sandbox: "sandbox", generation: 7, boot: "boot", home: Some(Ok(21)), originating_fence: 3 });
    assert(conflict == Err(WorkspaceProvenanceError::Conflict) && not_ready == Err(WorkspaceProvenanceError::NotReady) && missing == Err(WorkspaceProvenanceError::NotReady) && corrupt == Err(WorkspaceProvenanceError::Corrupt(19)) && (good matches Ok(plan) && plan.sandbox@ == "sandbox"@ && plan.generation == 7 && plan.boot@ == "boot"@ && plan.home_identity == 21 && plan.originating_fence == 3 && plan.workspace_id is None)); // checks workspace_provenance_result with create_workspace_provenance_client::check_workspace_provenance in create_workspace_provenance::exact_receiver_provenance_retains_home_error_and_origin
}

}

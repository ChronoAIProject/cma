use cma_core_store::operation_rules::workspace_claim_rules::{
    workspace_removal_claim, WorkspaceRemovalClaim, WorkspaceRemovalClaimError,
};
use cma_operation_runner::writer::ClaimRequest;
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;

verus! {
    pub fn removal_acquisition_preserves_decode_refusal_and_absence() {
        let missing = workspace_removal_claim::<u64>(Ok(None), WorkspaceRemovalClaim {
            workspace: "wks_1", status: WorkspaceStatus::Removing, revision: 8, target_present: false,
            request: ClaimRequest { holder: "replacement".to_owned(), now_ms: 180_000 },
        });
        let malformed = workspace_removal_claim(Err(7u64), WorkspaceRemovalClaim {
            workspace: "wks_1", status: WorkspaceStatus::Removing, revision: 8, target_present: false,
            request: ClaimRequest { holder: "replacement".to_owned(), now_ms: 180_000 },
        });
        assert(missing == Ok(None) && malformed == Err(WorkspaceRemovalClaimError::Decode(7))); // checks workspace_removal_claim_result as workspace_removal_claim_result with workspace_claim_rules_client::removal_acquisition_preserves_decode_refusal_and_absence in workspace_custody::removal_acquisition_preserves_decode_refusal_and_absence
    }
}

use cma_operation_runner::fenced_timeout::{create_workspace_claim_transaction::WorkspaceClaimStage,create_workspace_parent_read::*};
use vstd::prelude::*;

verus! {

pub fn check_workspace_claim_parent_read() {
    let missing_at_limit = workspace_claim_parent_read::<u64,u64>(Ok(None), i64::MAX as u64);
    let missing_over_limit = workspace_claim_parent_read::<u64,u64>(Ok(None), i64::MAX as u64 + 1);
    let found = workspace_claim_parent_read::<u64,u64>(Ok(Some(7)), u64::MAX);
    let error = workspace_claim_parent_read::<u64,u64>(Err(19), u64::MAX);
    assert((missing_at_limit matches WorkspaceClaimParentRead::ReadChild(value) && value == i64::MAX) && missing_over_limit is RevisionCorrupt && (found matches WorkspaceClaimParentRead::Found(7)) && (error matches WorkspaceClaimParentRead::Unavailable(19))); // checks workspace_claim_parent_read_result with create_workspace_parent_read_client::check_workspace_claim_parent_read in create_workspace_parent_read::parent_read_preserves_error_and_signed_revision_priority
}

pub fn check_workspace_orphan_child_read() {
    let driver = workspace_orphan_child_read::<u64,u64,u64>(Err(31), None);
    let missing = workspace_orphan_child_read::<u64,u64,u64>(Ok(None), Some(2));
    let no_kind = workspace_orphan_child_read::<u64,u64,u64>(Ok(Some(17)), None);
    let decode = workspace_orphan_child_read::<u64,u64,u64>(Ok(Some(17)), Some(2));
    assert((driver matches WorkspaceOrphanChildRead::Unavailable(31)) && missing is Declined && no_kind is Declined && (decode matches WorkspaceOrphanChildRead::Decode { child:17, kind:2 })); // checks workspace_orphan_child_read_result with create_workspace_parent_read_client::check_workspace_orphan_child_read in create_workspace_parent_read::orphan_child_preserves_error_and_decodes_only_present_kind
}

pub fn check_workspace_orphan_lease() {
    let absent = workspace_orphan_lease::<u64,u64,u64>(Ok(None));
    let present = workspace_orphan_lease::<u64,u64,u64>(Ok(Some(13)));
    let corrupt = workspace_orphan_lease::<u64,u64,u64>(Err(39));
    assert(absent == Ok(WorkspaceClaimStage::ParentMissing(None)) && present == Ok(WorkspaceClaimStage::ParentMissing(Some(13))) && corrupt == Err(39)); // checks workspace_orphan_lease_result with create_workspace_parent_read_client::check_workspace_orphan_lease in create_workspace_parent_read::orphan_decode_retains_optional_lease_and_corrupt_error
}

}

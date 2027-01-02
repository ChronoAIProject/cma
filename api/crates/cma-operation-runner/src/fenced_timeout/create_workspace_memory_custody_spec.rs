verus! {

use crate::writer::{authority_result, live_result, publication_parent_result, publication_target_result};

pub open spec fn memory_claim_lookup_result<W,P>(observed: MemoryClaimLookup<W,P>, next: MemoryClaimNext<W,P>) -> bool {
    &&& (next is Absent <==> observed matches MemoryClaimLookup::Workspace(None))
    &&& (next is ReadParent <==> observed matches MemoryClaimLookup::Workspace(Some(_)))
    &&& (next matches MemoryClaimNext::ReadParent(workspace) ==> observed == MemoryClaimLookup::Workspace(Some(workspace)))
    &&& (next is ParentMissing <==> observed matches MemoryClaimLookup::Parent { parent: None, .. })
    &&& (next is CheckEligibility <==> observed matches MemoryClaimLookup::Parent { parent: Some(_), .. })
    &&& (next matches MemoryClaimNext::CheckEligibility { workspace, parent } ==> observed == MemoryClaimLookup::Parent { workspace, parent: Some(parent) })
}

#[verifier::prophetic]
pub open spec fn memory_workspace_content_comparison_bound<W,F: FnOnce(W,W) -> bool>(observed: MemoryWorkspaceContent<'_,W>, same: F) -> bool {
    observed matches MemoryWorkspaceContent::Compare { current, claimed, .. } ==> {
        let pair = (current,claimed);
        &&& same.requires(pair)
        &&& forall|first: bool, second: bool| #[trigger] same.ensures(pair,first) && #[trigger] same.ensures(pair,second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn memory_workspace_expiry_read_result<W,F: FnOnce(W,W) -> bool>(observed: MemoryWorkspaceContent<'_,W>, same: F, next: Option<MemoryWorkspaceExpiry<'_>>) -> bool {
    let matches = observed matches MemoryWorkspaceContent::Compare { current, claimed, .. } && (exists|answer: bool| #[trigger] same.ensures((current,claimed),answer) && answer);
    &&& (observed matches MemoryWorkspaceContent::Compare { current, claimed, .. } ==>
        (exists|answer: bool| #[trigger] same.ensures((current, claimed), answer)))
    &&& (next is Some <==> matches)
    &&& (next matches Some(expiry) ==> observed matches MemoryWorkspaceContent::Compare { expiry: actual, .. }
        && expiry.stamp@ == actual.stamp@ && expiry.holder@ == actual.holder@)
}

pub open spec fn memory_workspace_live_result<E>(expiry: Result<i64,E>, status: WorkspaceStatus, holder: &str, numbered: &ActiveOpLease, now: i64, result: Result<(),MemoryWorkspaceCustodyError<E>>) -> bool {
    let is_live = expiry matches Ok(expiry) && live_result(true,status,Some(expiry),holder,numbered,now,true);
    &&& (result == Ok(()) <==> is_live)
    &&& (result == Err(MemoryWorkspaceCustodyError::Conflict) <==> expiry is Ok && !is_live)
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(_)) <==> expiry is Err)
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(error)) ==> expiry == Err(error))
}

pub open spec fn memory_workspace_parent_target_result<T,E>(built: Result<T,E>, actual: PublicationParent<'_>, supplied: PublicationParent<'_>, result: Result<T,MemoryWorkspaceCustodyError<E>>) -> bool {
    let matches = publication_parent_result(actual,supplied,true);
    &&& (result is Ok <==> built is Ok && matches)
    &&& (result matches Ok(target) ==> built == Ok(target))
    &&& (result == Err(MemoryWorkspaceCustodyError::Conflict) <==> built is Ok && !matches)
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(_)) <==> built is Err)
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(error)) ==> built == Err(error))
}

pub open spec fn memory_workspace_target_result<E>(actual: PublicationTarget<'_>, supplied: Result<PublicationTarget<'_>,E>, result: Result<(),MemoryWorkspaceCustodyError<E>>) -> bool {
    let matches = supplied matches Ok(target) && publication_target_result(Some(actual),target,true);
    &&& (result == Ok(()) <==> matches)
    &&& (result == Err(MemoryWorkspaceCustodyError::Conflict) <==> supplied is Ok && !matches)
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(_)) <==> supplied is Err)
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(error)) ==> supplied == Err(error))
}

pub open spec fn memory_workspace_authority_result<T>(effect: T, current: &ActiveOpLease, supplied: &ActiveOpLease, origin: u64, result: Option<T>) -> bool {
    &&& (result == Some(effect) <==> authority_result(current,supplied,origin,true))
    &&& (result is None <==> authority_result(current,supplied,origin,false))
}

pub open spec fn memory_workspace_pin_result<T>(effect: T, pinned: Option<PublicationTarget<'_>>, target: PublicationTarget<'_>, result: Option<T>) -> bool {
    &&& (result == Some(effect) <==> publication_target_result(pinned,target,true))
    &&& (result is None <==> publication_target_result(pinned,target,false))
}

}

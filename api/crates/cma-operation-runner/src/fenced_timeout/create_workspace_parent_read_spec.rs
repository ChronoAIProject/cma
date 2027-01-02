verus! {

pub open spec fn workspace_claim_parent_read_result<P,E>(observed: Result<Option<P>,E>, revision: u64, action: WorkspaceClaimParentRead<P,E>) -> bool {
    &&& (action is Found <==> observed matches Ok(Some(_)))
    &&& (action matches WorkspaceClaimParentRead::Found(parent) ==> observed == Ok(Some(parent)))
    &&& (action is Unavailable <==> observed is Err)
    &&& (action matches WorkspaceClaimParentRead::Unavailable(error) ==> observed == Err(error))
    &&& (action is ReadChild <==> observed == Ok(None) && revision <= i64::MAX)
    &&& (action matches WorkspaceClaimParentRead::ReadChild(signed) ==> signed as int == revision as int)
    &&& (action is RevisionCorrupt <==> observed == Ok(None) && revision > i64::MAX)
}

pub open spec fn workspace_orphan_child_read_result<C,K,E>(observed: Result<Option<C>,E>, kind: Option<K>, action: WorkspaceOrphanChildRead<C,K,E>) -> bool {
    &&& (action is Unavailable <==> observed is Err)
    &&& (action matches WorkspaceOrphanChildRead::Unavailable(error) ==> observed == Err(error))
    &&& (action is Declined <==> observed == Ok(None) || (observed matches Ok(Some(_)) && kind is None))
    &&& (action is Decode <==> (observed matches Ok(Some(_)) && kind is Some))
    &&& (action matches WorkspaceOrphanChildRead::Decode { child, kind: selected } ==> observed == Ok(Some(child)) && kind == Some(selected))
}

pub open spec fn workspace_orphan_lease_result<C,L,E>(observed: Result<Option<L>,E>, result: Result<WorkspaceClaimStage<C,Option<L>>,E>) -> bool {
    &&& (result is Ok <==> observed is Ok)
    &&& (result matches Ok(stage) ==> stage matches WorkspaceClaimStage::ParentMissing(lease) && observed == Ok(lease))
    &&& (result matches Err(error) ==> observed == Err(error))
}

}

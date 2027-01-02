verus! {

pub open spec fn workspace_provenance_result<I,E>(target: WorkspaceMutationTarget<'_,Option<Result<I,E>>>, result: Result<WorkspaceProvenance<'_,I>,WorkspaceProvenanceError<E>>) -> bool {
    &&& (result == Err(WorkspaceProvenanceError::Conflict) <==> target is Conflict)
    &&& (result == Err(WorkspaceProvenanceError::NotReady) <==> target is NotReady || target matches WorkspaceMutationTarget::Target { home: None, .. })
    &&& (result matches Err(WorkspaceProvenanceError::Corrupt(_)) <==> target matches WorkspaceMutationTarget::Target { home: Some(Err(_)), .. })
    &&& (result matches Err(WorkspaceProvenanceError::Corrupt(error)) ==> target matches WorkspaceMutationTarget::Target { home: Some(Err(actual)), .. } && actual == error)
    &&& (result is Ok <==> target matches WorkspaceMutationTarget::Target { home: Some(Ok(_)), .. })
    &&& (result matches Ok(plan) ==> target matches WorkspaceMutationTarget::Target { sandbox, generation, boot, home: Some(Ok(identity)), originating_fence }
        && plan.sandbox@ == sandbox@ && plan.generation == generation && plan.boot@ == boot@
        && plan.home_identity == identity && plan.originating_fence == originating_fence && plan.workspace_id is None)
}

}

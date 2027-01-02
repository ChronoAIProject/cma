verus! {

use crate::workspace::attempt::inspection_retry_result;

pub open spec fn workspace_initialization_inspection_result<P,R,F>(observed: WorkspaceInitializationInspection<'_,P,R,F>, action: WorkspaceInitializationInspectionAction<P,R,F>) -> bool {
    &&& (action is Request <==> observed is Found)
    &&& (action matches WorkspaceInitializationInspectionAction::Request { parent,runtime } ==> observed == WorkspaceInitializationInspection::Found { parent,runtime })
    &&& (action is Refused <==> observed is Failed)
    &&& (action matches WorkspaceInitializationInspectionAction::Refused { failure,retryable } ==> observed matches WorkspaceInitializationInspection::Failed { failure:original,class,retryable:was_retryable }
        && failure == original && inspection_retry_result(class,was_retryable,retryable))
}

pub open spec fn workspace_initialization_target_result<P,R,Q,O,E>(observed:WorkspaceInitializationTargetObservation<P,R,Q,O,E>,action:WorkspaceInitializationTargetAction<P,R,Q,O,E>) -> bool {
    &&& (action is ConfirmOwner <==> observed matches WorkspaceInitializationTargetObservation::Request { observed:Ok(_), .. })
    &&& (action matches WorkspaceInitializationTargetAction::ConfirmOwner { parent,runtime,request } ==> observed == WorkspaceInitializationTargetObservation::Request { parent,runtime,observed:Ok(request) })
    &&& (action is RequestRefused <==> observed matches WorkspaceInitializationTargetObservation::Request { observed:Err(_), .. })
    &&& (action matches WorkspaceInitializationTargetAction::RequestRefused(error) ==> observed matches WorkspaceInitializationTargetObservation::Request { observed:Err(original), .. } && error == original)
    &&& (action is OwnerMissing <==> observed matches WorkspaceInitializationTargetObservation::Owner { owner:None, .. })
    &&& (action is Pin <==> observed matches WorkspaceInitializationTargetObservation::Owner { owner:Some(_), .. })
    &&& (action matches WorkspaceInitializationTargetAction::Pin {parent,runtime,request,owner} ==> observed == WorkspaceInitializationTargetObservation::Owner {parent,runtime,request,owner:Some(owner)})
}

pub open spec fn workspace_initialization_reply_result(observed:WorkspaceInitializationAdapterReply<'_>,reply:RuntimeReply<'_>) -> bool {
    &&& (reply is Stale <==> observed is Stale)
    &&& (reply is Discard <==> observed is Discard)
    &&& (reply matches RuntimeReply::Discard(proof) ==> observed == WorkspaceInitializationAdapterReply::Discard(proof))
    &&& (reply is Unavailable <==> observed is Unavailable)
    &&& !(reply is Receipt)
}

pub open spec fn workspace_initialization_discard_result<D,E>(error:E,evidence:Option<D>,action:WorkspaceInitializationDiscard<D,E>) -> bool {
    &&& (action is Publish <==> evidence is Some)
    &&& (action matches WorkspaceInitializationDiscard::Publish(proof) ==> evidence == Some(proof))
    &&& (action is Retry <==> evidence is None)
    &&& (action matches WorkspaceInitializationDiscard::Retry(original) ==> error == original)
}


pub open spec fn workspace_initialization_failure_result(observed: WorkspaceInitializationFailure<'_>, reply: RuntimeReply<'_>) -> bool {
    match observed {
        WorkspaceInitializationFailure::StaleFence => workspace_initialization_reply_result(WorkspaceInitializationAdapterReply::Stale, reply),
        WorkspaceInitializationFailure::InitializeWorkspaceDiscarded(proof) => workspace_initialization_reply_result(WorkspaceInitializationAdapterReply::Discard(proof), reply),
        _ => workspace_initialization_reply_result(WorkspaceInitializationAdapterReply::Unavailable, reply),
    }
}

}

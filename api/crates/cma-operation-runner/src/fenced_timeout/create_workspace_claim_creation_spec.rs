verus! {

use crate::writer::creation_result;

pub open spec fn workspace_mongo_creation_read_result<D>(input:WorkspaceCreationProbe<'_>, raw:Option<D>, result:WorkspaceCreationRead<D>) -> bool {
    let unbound = !input.binding_present;
    let bound_equal = input.binding_present && (input.binding_projection matches Some(answer) && answer);
    let start = raw is None && unbound && input.status is Preparing && input.attempts == 0 && !input.resolved_commit_present && !input.recovery_present && input.staged_work_fence == 1;
    let decode = raw is Some && (unbound || bound_equal);
    &&& (result is Start <==> start)
    &&& (result matches WorkspaceCreationRead::Start(operation) ==> operation@ == "workspace:"@ + input.workspace@ + ":create"@)
    &&& (result is Decode <==> decode)
    &&& (result matches WorkspaceCreationRead::Decode {raw:original,binding_matches} ==> raw == Some(original)
        && (binding_matches is None <==> unbound) && (binding_matches matches Some(answer) ==> bound_equal && answer))
    &&& (result is Decline <==> !start && !decode)
}

pub open spec fn workspace_mongo_creation_plan_result<E>(plan:LeasePlan, incumbent:Option<ActiveOpLease>, result:Result<Option<ActiveOpLease>,WorkspaceCreationFailure<E>>) -> bool {
    match plan {
        LeasePlan::Replace(lease) => result == Ok(Some(lease)),
        LeasePlan::Decline => result == Ok(None),
        LeasePlan::Resume => (incumbent is Some ==> result == Ok(incumbent)) && (incumbent is None ==> result == Err(WorkspaceCreationFailure::Conflict)),
        LeasePlan::Conflict | LeasePlan::Restart(_) => result == Err(WorkspaceCreationFailure::Conflict),
    }
}

pub open spec fn workspace_mongo_creation_result<E>(observed:WorkspaceMongoCreation<E>,request:ClaimRequest,result:Result<Option<ActiveOpLease>,WorkspaceCreationFailure<E>>) -> bool {
    match observed {
        WorkspaceMongoCreation::First {operation_id} =>
            exists|plan:LeasePlan| #[trigger] creation_result(CreationSnapshot::First { operation_id },request,plan)
                && workspace_mongo_creation_plan_result(plan,None,result),
        WorkspaceMongoCreation::Incumbent {decoded,binding_matches,origin_key_present} => match decoded {
            Err(error) => result == Err(WorkspaceCreationFailure::Decode(error)),
            Ok(incumbent) => exists|plan:LeasePlan| #[trigger] creation_result(CreationSnapshot::Existing {
                lease:&incumbent, custody:ObservedCustody::Mongo {binding_matches,origin_key_present},
            },request,plan) && workspace_mongo_creation_plan_result(plan,Some(incumbent),result),
        },
    }
}

}

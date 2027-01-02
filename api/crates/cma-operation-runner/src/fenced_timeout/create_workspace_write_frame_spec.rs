verus! {

use cma_sandbox_domain::lease::lease_facts;

pub open spec fn workspace_publication_guard_result<F,W,T>(workspace: &str, revision: i64, lease: &ActiveOpLease, selection: &WorkspaceTerminalSelection<F>, work: W, target: T, guard: WorkspacePublicationGuard<'_,W,T>) -> bool {
    let facts = lease_facts(lease);
    let deadline = selection is Ready || (selection is Removed && !(facts.7 is FencingRollback));
    &&& guard.workspace@ == workspace@
    &&& guard.revision == revision && guard.work == work && guard.target == target
    &&& (guard.from@ == "removing"@ && guard.kind@ == "remove_workspace"@ <==> selection is Removed)
    &&& (guard.from@ == "preparing"@ && guard.kind@ == "create_workspace"@ <==> !(selection is Removed))
    &&& (guard.operation@, guard.member@, guard.fence, guard.deadline_at_ms, guard.phase) == (facts.0,facts.4,facts.2,facts.6,facts.7)
    &&& guard.clock_comparison@ == "$lt"@ && guard.clock_conversion@ == "$toLong"@ && guard.server_clock@ == "$$NOW"@
    &&& guard.lease_clock_field@ == "$op_lease.lease_until_ms"@
    &&& (guard.deadline_clock_field is Some <==> deadline)
    &&& (guard.deadline_clock_field matches Some(field) ==> field@ == "$op_lease.deadline_at_ms"@)
    &&& guard.cleanup_execution_field@ == "channel_reuse_cleanup_execution"@
    &&& guard.cleanup_admission_field@ == "owned_workspace_cleanup_admission_v1"@ && !guard.cleanup_exists
}

pub open spec fn workspace_terminal_write_result<F,D,E>(selection: &WorkspaceTerminalSelection<F>, fields: D, witness: WorkspaceDiscardWitness<D,E>, action: WorkspaceTerminalWrite<D,E>) -> bool {
    &&& (action is Fenced <==> !(selection is Failed))
    &&& (action is ReadDiscarded <==> selection is Failed && witness is Unread)
    &&& (action is Corrupt <==> selection is Failed && witness matches WorkspaceDiscardWitness::Read(Err(_)))
    &&& (action is Discard <==> selection is Failed && witness matches WorkspaceDiscardWitness::Read(Ok(_)))
    &&& (action matches WorkspaceTerminalWrite::Fenced { fields: actual, unset_pod } ==> actual == fields && unset_pod@ == "workspace_effect_predecessor_pod_v1"@)
    &&& (action matches WorkspaceTerminalWrite::ReadDiscarded { fields: actual, field } ==> actual == fields && field@ == "op_lease"@)
    &&& (action matches WorkspaceTerminalWrite::Corrupt(error) ==> witness == WorkspaceDiscardWitness::Read(Err(error)))
    &&& (action matches WorkspaceTerminalWrite::Discard { fields: actual, retained, retained_field, unset_lease, unset_claim, unset_target, unset_pod }
        ==> actual == fields && witness == WorkspaceDiscardWitness::Read(Ok(retained))
        && retained_field@ == "discarded_initialization_lease"@
        && unset_lease@ == "op_lease"@ && unset_claim@ == "workspace_operation_claim"@
        && unset_target@ == "workspace_effect_target"@ && unset_pod@ == "workspace_effect_predecessor_pod_v1"@)
}

pub open spec fn workspace_terminal_ack_result<D,E>(observed: WorkspaceWriteObservation<D,E>, result: Result<(),WorkspaceWriteFailure<D,E>>) -> bool {
    let applied = observed == WorkspaceWriteObservation::Discard(Ok(1)) || observed == WorkspaceWriteObservation::Fenced(Ok(WorkspaceFencedWrite::Applied));
    let driver = observed matches WorkspaceWriteObservation::Discard(Err(_));
    let guard = observed matches WorkspaceWriteObservation::Fenced(Err(_));
    &&& (result == Ok(()) <==> applied)
    &&& (result matches Err(WorkspaceWriteFailure::Driver(_)) <==> driver)
    &&& (result matches Err(WorkspaceWriteFailure::Guard(_)) <==> guard)
    &&& (result == Err(WorkspaceWriteFailure::Conflict) <==> !applied && !driver && !guard)
    &&& (result matches Err(WorkspaceWriteFailure::Driver(error)) ==> observed == WorkspaceWriteObservation::Discard(Err(error)))
    &&& (result matches Err(WorkspaceWriteFailure::Guard(error)) ==> observed == WorkspaceWriteObservation::Fenced(Err(error)))
}

pub open spec fn workspace_commit_readback_result<T,D,E>(observed: Result<Option<T>,D>, original: E, action: WorkspaceCommitReadback<T,D,E>) -> bool {
    &&& (action is ReadFailed <==> observed is Err)
    &&& (action matches WorkspaceCommitReadback::ReadFailed(error) ==> observed == Err(error))
    &&& (action is Absent <==> observed == Ok(None))
    &&& (action matches WorkspaceCommitReadback::Absent(error) ==> error == original)
    &&& (action is Compare <==> observed matches Ok(Some(_)))
    &&& (action matches WorkspaceCommitReadback::Compare { observed: current, commit_error } ==> observed == Ok(Some(current)) && commit_error == original)
}

}

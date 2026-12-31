verus! {

pub open spec fn no_pending_approvals_rule<E>(kept: Map<String, E>) -> bool {
    kept == Map::<String, E>::empty()
}

pub open spec fn turn_boundary(event: AgentLogEvent) -> bool {
    event is TurnStarted || event is TurnCompleted || event is TurnFailed || event is TurnInterrupted
}

pub open spec fn pending_approval_change_rule(event: AgentLogEvent, change: PendingApprovalChange) -> bool {
    &&& event matches AgentLogEvent::ApprovalRequested { approval_id } ==>
        (change matches PendingApprovalChange::Request(id) && id@ == approval_id@)
    &&& event matches AgentLogEvent::ApprovalResolved { approval_id } ==>
        (change matches PendingApprovalChange::Resolve(id) && id@ == approval_id@)
    &&& change is Request ==> event is ApprovalRequested
    &&& change is Resolve ==> event is ApprovalResolved
    &&& change is Reset <==> turn_boundary(event) || event is Stopped || event is Deleted
}

}

verus! {

pub open spec fn wait_outcome_rule(
    resolution: Option<ApprovalResolution>, disposition: TimeoutDisposition, cause: TurnTimeoutCause,
    outcome: Option<ExternalApprovalResolution>,
) -> bool {
    match resolution {
        Some(answer) => outcome is Some && match outcome->0 {
            ExternalApprovalResolution::Approved => answer is Approved,
            ExternalApprovalResolution::Denied => answer is Denied,
            ExternalApprovalResolution::Expired => answer is Expired,
            ExternalApprovalResolution::Disconnected => answer is Disconnected,
            _ => false,
        },
        None => match outcome {
            None => disposition is Armed || disposition is Dormant,
            Some(ExternalApprovalResolution::TimedOut) => disposition is Terminal
                && (cause is ServiceDeadline || cause is ApprovalBudget),
            Some(ExternalApprovalResolution::Cancelled) => disposition is Superseded
                || (disposition is Terminal && !(cause is ServiceDeadline || cause is ApprovalBudget)),
            _ => false,
        },
    }
}

pub open spec fn observed_wait_rule(
    operation: &ApprovalOperation, disposition: TimeoutDisposition, cause: TurnTimeoutCause, episode: i64,
    exhausted: Option<i64>, wait: Option<ObservedWait>,
) -> bool {
    &&& wait is Some == operation.started_at_ms is Some
    &&& wait is Some ==> {
        let wait = wait->0;
        let end = super::waits::episode_end(operation.started_at_ms->0, operation.expires_at_ms, episode);
        &&& wait_outcome_rule(operation.resolution, disposition, cause, wait.resolution)
        &&& if wait.resolution is Some {
            wait.start_ms == 0 && wait.deadline_ms == 0
        } else {
            &&& wait.start_ms == operation.started_at_ms->0
            &&& wait.deadline_ms == if exhausted is Some && exhausted->0 < end { exhausted->0 as int } else { end }
        }
    }
}

pub open spec fn same_outcome_rule(
    left: Option<ExternalApprovalResolution>, right: Option<ExternalApprovalResolution>, same: bool,
) -> bool {
    same == (left == right)
}

pub open spec fn same_view(left: ApprovalView, right: ApprovalView) -> bool {
    left.id@ == right.id@ && left.provider@ == right.provider@ && left.wait == right.wait
}

pub open spec fn published_view_rule(before: &[ApprovalView], view: &ApprovalView, published: bool) -> bool {
    published == exists |i: int| 0 <= i < before@.len() && same_view(#[trigger] before@[i], *view)
}

pub open spec fn event_history_rule(
    same_turn: bool, same_action: bool, same_state: bool, revision: u64, previous: u64, follows: bool,
) -> bool {
    follows == (same_turn && same_action && (revision > previous || (revision == previous && same_state)))
}

pub open spec fn approval_event_rule<Payload>(
    view: ApprovalView, turn: u64, revision: u64, waiting_since: String, deadline_at: String,
    event: AgentLogKind<Payload>,
) -> bool {
    match event {
        AgentLogKind::ExternalApprovalRequested {
            approval_id, provider, turn_sequence, revision: at, waiting_since: since, deadline_at: until,
        } => {
            &&& view.wait.resolution is None
            &&& approval_id == view.id && provider == view.provider
            &&& turn_sequence == turn && at == revision
            &&& since == waiting_since && until == deadline_at
        },
        AgentLogKind::ExternalApprovalResolved { approval_id, provider, turn_sequence, revision: at, resolution } => {
            &&& view.wait.resolution == Some(resolution)
            &&& approval_id == view.id && provider == view.provider
            &&& turn_sequence == turn && at == revision
        },
        _ => false,
    }
}

}

verus! {

pub open spec fn ownership_finish_rule(observed: Option<AgentStatus>, result: Option<OwnershipFinishPlan>) -> bool {
    match observed {
        None => result == Some(OwnershipFinishPlan::DetachThenHandoff),
        Some(status) =>
            if status == AgentStatus::Failed {
                result == Some(OwnershipFinishPlan::DetachThenBackgroundHandoff)
            } else if status == AgentStatus::Deleted || status == AgentStatus::Stopped {
                result == Some(OwnershipFinishPlan::DetachThenHandoff)
            } else {
                result.is_none()
            },
    }
}

pub open spec fn ownership_defer_rule(observed: Option<(AgentStatus, bool, bool)>, result: bool) -> bool {
    result <==> match observed {
        Some((status, stopping, deleted)) =>
            !stopping && !deleted &&
            (status == AgentStatus::Starting || status == AgentStatus::Ready ||
                status == AgentStatus::Working || status == AgentStatus::WaitingApproval),
        None => false,
    }
}

}

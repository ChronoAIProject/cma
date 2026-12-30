verus! {
pub open spec fn lifecycle_creation_granted_rule(own: bool, create: bool, workspace: bool, sandbox: bool, result: bool) -> bool {
    result <==> (own && ((!workspace && !sandbox) ==> create))
}
pub open spec fn lifecycle_submission_fenced_rule(covered: bool, replay: bool, fence: bool, result: bool) -> bool {
    result <==> (covered ==> replay || fence)
}
pub open spec fn lifecycle_replay_qualification_rule(
    requested_operation: Option<&str>,
    recorded_operation: &str,
    recorded_wire: Option<(&str, &str)>,
    requested_deployment: &str,
    requested_digest: &str,
    result: ReplayQualification,
) -> bool {
    let current = requested_operation.is_none() || requested_operation.unwrap()@ == recorded_operation@;
    let original = recorded_wire.is_some()
        && recorded_wire.unwrap().0@ == requested_deployment@
        && recorded_wire.unwrap().1@ == requested_digest@;
    match result {
        ReplayQualification::StaleFence => !current,
        ReplayQualification::MissingWire => current && !original,
        ReplayQualification::Allowed => current && original,
    }
}

pub open spec fn lifecycle_retained_parent_rule(recorded: Option<&str>, observed: &str, result: bool) -> bool {
    result <==> (recorded.is_some() ==> recorded.unwrap()@ == observed@)
}
pub open spec fn lifecycle_takeover_eligible_rule(assigned_bucket: Option<bool>, rank_zero: bool, holder_live: bool, result: bool) -> bool {
    result <==> (!holder_live && (assigned_bucket == Some(true) || (assigned_bucket.is_none() && rank_zero)))
}
pub open spec fn lifecycle_cancellation_settled_rule(failed: bool, sandbox: bool, agent: bool, result: bool) -> bool {
    result <==> (failed && !(sandbox || agent))
}
pub open spec fn lifecycle_terminal_state_rule(limit: bool, error: bool, agent: bool, result: TerminalState) -> bool {
    match result {
        TerminalState::Limit => limit,
        TerminalState::Conflict => !limit && error,
        TerminalState::Ready => !limit && !error && agent,
        TerminalState::Incomplete => !limit && !error && !agent,
    }
}
pub open spec fn lifecycle_repository_setup_allowed_rule(selected: bool, managed: bool, parent: bool, result: bool) -> bool {
    result <==> (selected ==> managed && !parent)
}
pub open spec fn lifecycle_pin_image_rule(canary: bool, explicit: bool, desktop: bool, machine: bool, result: bool) -> bool {
    !result <==> (!canary && !explicit && !desktop && !machine)
}
pub open spec fn lifecycle_add_github_scope_rule(public_repository: bool, repository_work: bool, present: bool, result: bool) -> bool {
    result <==> (repository_work && !(public_repository || present))
}
}

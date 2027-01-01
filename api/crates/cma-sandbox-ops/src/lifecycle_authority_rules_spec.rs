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
pub open spec fn lifecycle_contextual_replay_rule(
    contextual: bool, actor: Option<Option<&str>>, caller: &str, result: ContextualReplay,
) -> bool {
    let ordinary = actor.is_none()
        || (actor.unwrap().is_some() && actor.unwrap().unwrap()@ == caller@);
    match result {
        ContextualReplay::NoParent => !contextual,
        ContextualReplay::ObserveParent => contextual && ordinary,
        ContextualReplay::Forbidden => contextual && !ordinary,
    }
}
pub open spec fn lifecycle_takeover_eligible_rule(shard: Option<u16>, assigned: &[u16], rank_zero: bool, holder: &str, live: &[String], result: bool) -> bool {
    let local = match shard {
        Some(bucket) => exists|i: int| 0 <= i < assigned@.len() && assigned@[i] == bucket,
        None => rank_zero,
    };
    result <==> local && (forall|i: int| 0 <= i < live@.len() ==> live@[i]@ != holder@)
}
pub open spec fn lifecycle_cancellation_settled_rule(
    status: &str, sandbox: Option<&str>, agent: Option<&str>, result: bool,
) -> bool {
    result <==> (status@ == "failed"@ && sandbox.is_none() && agent.is_none())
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

pub open spec fn lifecycle_contextual_parent_rule(
    workspace: Option<&str>, sandbox: Option<&str>, actor: Option<Option<&str>>, caller: &str,
    result: ContextualParent<'_>,
) -> bool {
    let has_parent = workspace.is_some() || sandbox.is_some();
    let foreign = actor.is_some() && (actor.unwrap().is_none() || actor.unwrap().unwrap()@ != caller@);
    match result {
        ContextualParent::NoParent => !has_parent,
        ContextualParent::Forbidden => has_parent && foreign,
        ContextualParent::Workspace(id) => !foreign && workspace.is_some() && id@ == workspace.unwrap()@,
        ContextualParent::Sandbox(id) => !foreign && workspace.is_none() && sandbox.is_some() && id@ == sandbox.unwrap()@,
    }
}

pub open spec fn lifecycle_replay_sandbox_access_rule<E>(
    read: ReplaySandboxRead<E>, result: Result<(), ReplaySandboxRefusal<E>>,
) -> bool {
    match result {
        Ok(()) => read is Accessible,
        Err(ReplaySandboxRefusal::Forbidden) => read is Missing,
        Err(ReplaySandboxRefusal::Service(error)) => read == ReplaySandboxRead::Failed(error),
    }
}
}

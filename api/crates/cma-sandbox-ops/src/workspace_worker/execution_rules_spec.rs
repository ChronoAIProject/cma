verus! {

pub open spec fn scoped_workspace_claim_rule(requested: (&str, &str), claimed: (&str, &str), holder: Option<&str>, scoped_holder: &str, result: bool) -> bool {
    result == (holder.is_some() &&
        (claimed.0@, claimed.1@, holder.unwrap()@) == (requested.0@, requested.1@, scoped_holder@))
}

pub open spec fn scoped_workspace_member_rule(claimed_by: &str, current_member: &str, result: bool) -> bool {
    result == (current_member@ == claimed_by@)
}

pub open spec fn workspace_execution_pin_rule(already_pinned: bool, current_revision: u64, result: WorkspaceExecutionPin) -> bool {
    match result {
        WorkspaceExecutionPin::Retain => already_pinned,
        WorkspaceExecutionPin::Save(next) => !already_pinned && next as int == current_revision as int + 1,
        WorkspaceExecutionPin::Overflow => !already_pinned && current_revision == u64::MAX,
    }
}

pub open spec fn workspace_execution_route_rule(status: WorkspaceStatus, result: WorkspaceExecutionRoute) -> bool {
    (result == WorkspaceExecutionRoute::Initialize <==> status == WorkspaceStatus::Preparing)
    && (result == WorkspaceExecutionRoute::Remove <==> status == WorkspaceStatus::Removing)
    && (result == WorkspaceExecutionRoute::Conflict <==> status != WorkspaceStatus::Preparing && status != WorkspaceStatus::Removing)
}

pub open spec fn workspace_completed_prefix<E>(outcomes: Seq<Result<bool, E>>, end: int) -> nat
    decreases end,
{
    if end <= 0 { 0 } else {
        workspace_completed_prefix(outcomes, end - 1) + if outcomes[end - 1] == Ok(true) { 1nat } else { 0nat }
    }
}

pub open spec fn workspace_first_dispatch_error<E>(
    outcomes: Seq<Result<bool, E>>, end: int, error: Option<usize>,
) -> bool {
    match error {
        None => forall|i: int| 0 <= i < end ==> (#[trigger] outcomes[i]) is Ok,
        Some(first) => first < end && outcomes[first as int] is Err
            && (forall|i: int| 0 <= i < first ==> (#[trigger] outcomes[i]) is Ok),
    }
}

pub open spec fn workspace_dispatch_outcomes_rule<E>(
    outcomes: &[Result<bool, E>], result: (usize, Option<usize>),
) -> bool {
    result.0 == workspace_completed_prefix(outcomes@, outcomes@.len() as int)
        && workspace_first_dispatch_error(outcomes@, outcomes@.len() as int, result.1)
}

pub open spec fn workspace_claim_execution_pin_rule(status: WorkspaceStatus, result: bool) -> bool {
    result <==> status == WorkspaceStatus::Preparing
}

}

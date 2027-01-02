verus! {

pub open spec fn workspace_publication_identity(fields: WorkspacePublicationFields<'_>) -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, u64) {
    (fields.id@, fields.sandbox@, fields.owner@, fields.name@, fields.path@, fields.revision)
}

pub open spec fn create_workspace_publication_result(
    status: WorkspaceStatus, lease: &ActiveOpLease, now: i64, claimed: WorkspacePublicationFields<'_>,
    parent_id: &str, parent_owner: &str, effect: CreateWorkspaceEffect<'_>, plan: CreateWorkspacePublication,
) -> bool {
    let fields = cma_sandbox_domain::lease::lease_facts(lease);
    let eligible = status is Preparing && fields.1 is CreateWorkspace
        && (claimed.sandbox@, claimed.owner@) == (parent_id@, parent_owner@);
    let ready = effect matches CreateWorkspaceEffect::Ready(candidate)
        && eligible && workspace_publication_identity(claimed) == workspace_publication_identity(candidate)
        && fields.7 is Executing && now < fields.6;
    let discarded = eligible && effect is Discard;
    &&& (plan is Ready <==> ready)
    &&& (plan is Discard <==> discarded)
    &&& (plan is Conflict <==> !ready && !discarded)
}

pub open spec fn workspace_terminal_fields_result<F>(selection: &WorkspaceTerminalSelection<F>, phase: OpExecPhase, fields: WorkspaceTerminalFields<'_,F>) -> bool {
    &&& (fields.status is Ready <==> selection is Ready)
    &&& (fields.status is Failed <==> selection is Failed)
    &&& (fields.status is Removed <==> selection is Removed)
    &&& (fields.failure is Some <==> selection is Failed)
    &&& (selection matches WorkspaceTerminalSelection::Failed(failure) ==> fields.failure == Some(failure))
    &&& (fields.requires_live_execution <==> selection is Ready || (selection is Removed && !(phase is FencingRollback)))
    &&& (fields.retain_discarded_lease <==> selection is Failed)
    &&& (fields.settle_creation_recovery <==> !(selection is Removed))
}

pub open spec fn workspace_terminal_event_result<C,F>(
    selection: WorkspaceTerminalSelection<F>, commit: Option<C>, event: WorkspaceTerminalEvent<C,F>,
) -> bool {
    &&& (event is Ready <==> selection is Ready && commit is Some)
    &&& (event is MissingCommit <==> selection is Ready && commit is None)
    &&& (event is Failed <==> selection is Failed)
    &&& (event is Removed <==> selection is Removed)
    &&& (event matches WorkspaceTerminalEvent::Ready(value) ==> commit == Some(value))
    &&& (event matches WorkspaceTerminalEvent::Failed(value) ==> selection == WorkspaceTerminalSelection::Failed(value))
}

pub open spec fn workspace_commit_action_result<E>(
    workspace: &str, terminal: WorkspaceStatus, lease: &ActiveOpLease,
    observed: WorkspaceCommitObservation<E>, action: WorkspaceCommitAction<'_,E>,
) -> bool {
    let facts = cma_sandbox_domain::lease::lease_facts(lease);
    &&& (action is Committed <==> observed is Committed)
    &&& (action is ReadBack <==> observed is Unknown)
    &&& (action is Unavailable <==> observed is Retry || observed is Failed)
    &&& (action matches WorkspaceCommitAction::ReadBack(key, error) ==> {
        &&& observed == WorkspaceCommitObservation::Unknown(error)
        &&& (key.workspace@, key.status, key.operation@, key.fence, key.member@) == (workspace@, terminal, facts.0, facts.2, facts.4)
        &&& (key.field is Discarded <==> terminal is Failed)
        &&& (key.field is Numbered <==> !(terminal is Failed))
    })
    &&& (action matches WorkspaceCommitAction::Unavailable(error) ==> observed == WorkspaceCommitObservation::Retry(error) || observed == WorkspaceCommitObservation::Failed(error))
}

#[verifier::prophetic]
pub open spec fn workspace_commit_comparison_bound<T,F: FnOnce(T,T) -> bool>(intended: T, observed: Option<T>, same: F) -> bool {
    match observed {
        None => observed is None,
        Some(actual) => {
            let pair = (intended, actual);
            &&& same.requires(pair)
            &&& forall|first: bool, second: bool| #[trigger] same.ensures(pair,first) && #[trigger] same.ensures(pair,second) ==> first == second
        },
    }
}

#[verifier::prophetic]
pub open spec fn workspace_commit_confirmation_result<T,E,F: FnOnce(T,T) -> bool>(intended: T, observed: Option<T>, same: F, error: E, result: Result<(),E>) -> bool {
    let agrees = observed matches Some(actual) && (exists|answer: bool| #[trigger] same.ensures((intended,actual),answer) && answer);
    &&& (observed matches Some(actual) ==>
        (exists|answer: bool| #[trigger] same.ensures((intended, actual), answer)))
    &&& (result == Ok(()) <==> agrees)
    &&& (result == Err(error) <==> !agrees)
}

}

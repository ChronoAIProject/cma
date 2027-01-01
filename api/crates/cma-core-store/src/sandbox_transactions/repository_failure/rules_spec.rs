use vstd::string::StringSliceAdditionalSpecFns;

verus! {

/// The late check has at most one result.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall|one: T, other: T| #[trigger] late.ensures((), one) && #[trigger] late.ensures((), other) ==> one == other
}

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(&A, &A) -> bool>(same: F, left: &A, right: &A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// The comparison of these two names has at most one answer.
#[verifier::prophetic]
pub open spec fn one_name<F: FnOnce(&str, &str) -> bool>(same: F, left: &str, right: &str) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// A stored name is present and is this one.
pub open spec fn names(stored: Option<&str>, name: &str) -> bool {
    stored is Some && stored->0@ == name@
}

/// The class begins with the eleven bytes of `repository_`.
pub open spec fn names_repository(class: &str) -> bool {
    let bytes = class.spec_bytes();
    let prefix = REPOSITORY_CLASS@;
    bytes.len() >= prefix.len() && forall|i: int| 0 <= i < prefix.len() ==> bytes[i] == #[trigger] prefix[i]
}

pub open spec fn repository_class_rule(class: &str, named: bool) -> bool {
    named == names_repository(class)
}

pub open spec fn initial_failure_rule(failed: FailedPreparation<'_>, initial: bool) -> bool {
    initial <==> {
        &&& failed.before is Preparing && failed.after is Failed
        &&& names_repository(failed.class) && !(failed.source is Other)
        &&& failed.is_initial && !failed.was_ready
        &&& failed.profile_slot == Some(0u16)
    }
}

pub open spec fn runs_only_its_creation(operation: Option<(MajorOpKind, OpExecPhase)>) -> bool {
    operation is Some ==> (operation->0).1 is Executing
        && ((operation->0).0 is ClaimPreparedSandbox || (operation->0).0 is ProvisionSandbox)
}

pub open spec fn allocation_is_held<R>(stored: StoredAllocation<'_, R>, failed: FailedRuntime<'_, R>) -> bool {
    &&& stored.owner@ == stored.workspace_owner@ && stored.sandbox_id@ == stored.workspace_sandbox@
    &&& stored.status is Provisioning || stored.status is Active
    &&& runs_only_its_creation(stored.operation) && !stored.provision_reserved
    &&& stored.runtime is Some
    &&& failed.generation > 0 && failed.bound_generation == Some(failed.generation)
    &&& stored.highest_generation == failed.generation && stored.key_generation == failed.key_generation
    &&& stored.workspace_profiles == 1
}

#[verifier::prophetic]
pub open spec fn asks_profile<R, F: FnOnce(&R, &R) -> bool>(
    stored: StoredAllocation<'_, R>, failed: FailedRuntime<'_, R>, same_runtime: F,
) -> bool {
    allocation_is_held(stored, failed) && same_runtime.ensures((stored.runtime->0, failed.binding), true)
}

#[verifier::prophetic]
pub open spec fn allocation_unchanged_rule<R, F: FnOnce(&R, &R) -> bool, G: FnOnce() -> bool>(
    stored: StoredAllocation<'_, R>, failed: FailedRuntime<'_, R>, same_runtime: F, own_profile: G, unchanged: bool,
) -> bool {
    if unchanged {
        asks_profile(stored, failed, same_runtime) && own_profile.ensures((), true)
    } else {
        ||| !allocation_is_held(stored, failed)
        ||| same_runtime.ensures((stored.runtime->0, failed.binding), false)
        ||| own_profile.ensures((), false)
    }
}

pub open spec fn original_allocation_rule(recorded: Option<&str>, sandbox_id: &str, other: Option<bool>, original: bool) -> bool {
    original <==> names(recorded, sandbox_id) || (recorded is None && other == Some(false))
}

pub open spec fn chooses_public(behavior: LifecycleBehavior) -> bool {
    behavior is RepositoryChoice || behavior is PublicRepository
}

pub open spec fn public_pin_is_prepared(task: RepositoryTask<'_>, prepared: PublicSource<'_>) -> bool {
    &&& chooses_public(task.behavior)
    &&& task.connected is None && task.commit is None
    &&& task.public is Some && (task.public->0).url@ == prepared.url@ && (task.public->0).commit@ == prepared.commit@
}

/// Everything about a connected pin except the name of its connection.
pub open spec fn connected_pin_is_prepared(task: RepositoryTask<'_>, reference: Option<&str>) -> bool {
    &&& task.behavior is RepositoryChoice && task.has_message
    &&& task.public is None && task.connected is Some
    &&& (task.connected->0).owner@ == task.owner@
    &&& names(task.repository, (task.connected->0).repository)
    &&& names(reference, (task.connected->0).commit) && names(task.commit, (task.connected->0).commit)
}

pub open spec fn requested_source_is_prepared(task: RepositoryTask<'_>, url: &str, reference: Option<&str>) -> bool {
    let asked = if task.commit is Some { task.commit } else { task.reference };
    &&& task.behavior is PromptRepository || task.behavior is ManagedRepository
    &&& task.has_message && names(task.repository, url)
    &&& if asked is Some { names(reference, asked->0) } else { reference is None }
}

/// The repository and the reference that a Workspace was prepared from.
pub open spec fn prepared_repository<'a>(source: PreparedSource<'a>) -> Option<(&'a str, Option<&'a str>)> {
    match source {
        PreparedSource::Repository(url, reference) => Some((url, reference)),
        _ => None,
    }
}

/// The purge time of a retirement that was answered as retired.
pub open spec fn answered_purge<'a>(answer: SealAnswer<'a>) -> Option<&'a str> {
    match answer {
        SealAnswer::Retired(purge_after) => Some(purge_after),
        _ => None,
    }
}

pub open spec fn asks_connection(task: RepositoryTask<'_>, source: PreparedSource<'_>) -> bool {
    !(task.names_sandbox || task.names_workspace) && prepared_repository(source) is Some && connected_pin_is_prepared(task, (prepared_repository(source)->0).1)
}

#[verifier::prophetic]
pub open spec fn task_source_rule<F: FnOnce(&str, &str) -> bool>(
    task: RepositoryTask<'_>, source: PreparedSource<'_>, names_connected: F, own: bool,
) -> bool {
    if asks_connection(task, source) {
        names_connected.ensures(((prepared_repository(source)->0).0, (task.connected->0).connected), own)
            && !names_connected.ensures(((prepared_repository(source)->0).0, (task.connected->0).connected), !own)
    } else {
        own <==> !(task.names_sandbox || task.names_workspace) && task.repository is Some && match source {
            PreparedSource::Public(prepared) => public_pin_is_prepared(task, prepared),
            PreparedSource::Repository(url, reference) => requested_source_is_prepared(task, url, reference),
            PreparedSource::Other => false,
        }
    }
}

pub open spec fn unreserved_rule(agent_recorded: bool, worktree: Option<bool>, free: bool) -> bool {
    free <==> worktree == Some(false) && !agent_recorded
}

pub open spec fn running_start_rule(kind: MajorOpKind, phase: OpExecPhase, starting: bool) -> bool {
    starting <==> phase is Executing && kind is StartAgent
}

pub open spec fn starting_agent_rule(agent: StartingAgent<'_>, own: bool) -> bool {
    own <==> {
        &&& agent.status is Starting && !agent.stop_requested && agent.has_no_effects
        &&& names(agent.origin_operation, agent.operation_id)
        &&& agent.recorded_agent is None || names(agent.recorded_agent, agent.agent_id)
        &&& (agent.owner@, agent.sandbox_id@, agent.workspace_id@)
            == (agent.workspace_owner@, agent.workspace_sandbox@, agent.failed_workspace@)
    }
}

pub open spec fn unsent_message_rule(
    first: Option<QueuedMessage<'_>>, task: Option<&str>, setup: Option<&str>, is_public: bool, unsent: bool,
) -> bool {
    unsent <==> first is Some && {
        let first = first->0;
        &&& first.state is Queued && first.attempt == 0 && first.dispatch_generation == 0 && !first.was_fenced
        &&& if task is Some { first.purpose == Some(MessagePurpose::Task) && names(task, first.text) } else { is_public && first.purpose == Some(MessagePurpose::Setup) && names(setup, first.text) }
    }
}

pub open spec fn worktree_is_child(worktree: ChildWorktree<'_>) -> bool {
    &&& names(worktree.agent, worktree.agent_id)
    &&& (worktree.owner@, worktree.sandbox_id@, worktree.workspace_id@)
        == (worktree.parent_owner@, worktree.parent_id@, worktree.parent_workspace@)
}

pub open spec fn empty_worktree_rule(worktree: ChildWorktree<'_>, empty: bool) -> bool {
    empty <==> worktree_is_child(worktree) && worktree.status is Creating && worktree.base_commit@.len() == 0
}

pub open spec fn removed_worktree_rule(worktree: ChildWorktree<'_>, removed: bool) -> bool {
    removed <==> worktree_is_child(worktree) && worktree.status is Removed
}

pub open spec fn held_row_rule(matched: u64, held: bool) -> bool {
    held <==> 0 < matched < 2
}

pub open spec fn bootstrap_children_rule(bootstrap: FailedBootstrap<'_>, children: Option<(&str, &str)>) -> bool {
    let own = bootstrap.owner@ == bootstrap.operation_owner@ && !(bootstrap.names_sandbox || bootstrap.names_workspace)
        && bootstrap.sandbox_id is Some && bootstrap.agent_id is Some;
    &&& children is Some <==> own
    &&& own ==> children->0 == (bootstrap.sandbox_id->0, bootstrap.agent_id->0)
}

pub open spec fn message_failed_with_start(first: FailedMessage<'_>) -> bool {
    first.state is Failed && first.is_valid && first.attempt == 0 && first.code is Some && first.code->0@ == "agent_startup_failed"@
}

pub open spec fn failed_agent_rule(agent: FailedAgent<'_>, first: Option<FailedMessage<'_>>, unsent: bool) -> bool {
    unsent <==> {
        &&& agent.status is Failed && agent.has_failure && !agent.was_ready
        &&& !(agent.has_generation || agent.has_conversation || agent.has_turn || agent.has_operation || agent.has_queue)
        &&& agent.owner@ == agent.operation_owner@ && names(agent.origin_operation, agent.operation_id)
        &&& names(agent.recorded_sandbox, agent.sandbox_id) && names(agent.recorded_agent, agent.agent_id)
        &&& first is Some && message_failed_with_start(first->0)
    }
}

pub open spec fn idle_parent_rule(parent: BootstrapParent<'_>, idle: bool) -> bool {
    idle <==> parent.workspace_profiles == 1 && !(parent.has_operation || parent.provision_reserved)
        && names(parent.origin_operation, parent.operation_id)
}

#[verifier::prophetic]
pub open spec fn own_workspace_rule<F: FnOnce() -> bool>(
    owner: &str, sandbox_owner: &str, profile_slot: Option<u16>, own_profile: F, own: bool,
) -> bool {
    if owner@ == sandbox_owner@ && profile_slot == Some(0u16) {
        own_profile.ensures((), own) && !own_profile.ensures((), !own)
    } else {
        !own
    }
}

pub open spec fn new_seal_rule(answer: SealAnswer<'_>, new: bool) -> bool {
    new <==> !(answer is Replayed || answer is Retired)
}

pub open spec fn published_failure_rule(outcome: TransitionOutcome, published: bool) -> bool {
    published <==> outcome is Applied
}

pub open spec fn confirming_purge_rule(answer: SealAnswer<'_>, purge_after: Option<&str>) -> bool {
    match purge_after {
        Some(purge_after) => answer == SealAnswer::Retired(purge_after),
        None => answer is Sealed || answer is Replayed,
    }
}

pub open spec fn held_seal<'a>(status: SandboxStatus, purge_after: Option<&'a str>, answer: SealAnswer<'_>) -> SealReadback<'a> {
    if status is Retired && purge_after is Some && (answered_purge(answer) is None || names(answered_purge(answer), purge_after->0)) {
        SealReadback::Retired(purge_after->0)
    } else if status is Retiring && !(answer is Retired) {
        SealReadback::Unchanged
    } else {
        SealReadback::Corrupt
    }
}

#[verifier::prophetic]
pub open spec fn seal_readback_rule<R, F: FnOnce(&R, &R) -> bool>(
    status: SandboxStatus, purge_after: Option<&str>, answer: SealAnswer<'_>, receipts: (&R, &R), same_receipt: F, readback: SealReadback<'_>,
) -> bool {
    ||| same_receipt.ensures((receipts.0, receipts.1), true) && readback == held_seal(status, purge_after, answer)
    ||| same_receipt.ensures((receipts.0, receipts.1), false) && readback is Corrupt
}

#[verifier::prophetic]
pub open spec fn confirmed_review_rule<R, E, F: FnOnce() -> Result<Option<R>, E>, G: FnOnce(&R, &R) -> bool>(
    expected: Option<&R>, stored: F, same: G, confirmed: Result<bool, E>,
) -> bool {
    match (expected, confirmed) {
        (None, _) => confirmed == Ok::<bool, E>(true),
        (Some(_), Err(error)) => stored.ensures((), Err(error)),
        (Some(expected), Ok(own)) => {
            ||| !own && stored.ensures((), Ok(None))
            ||| exists|review: R| #[trigger] stored.ensures((), Ok(Some(review))) && same.ensures((&review, expected), own)
        },
    }
}

pub open spec fn unsent_agent_rule(
    agent: StartingAgent<'_>, first: Option<QueuedMessage<'_>>, task: Option<&str>, setup: Option<&str>,
    is_public: bool, unsent: bool,
) -> bool {
    unsent == (starting_agent_rule(agent, true) && unsent_message_rule(first, task, setup, is_public, true))
}

#[verifier::prophetic]
pub open spec fn unused_start_rule<F: FnOnce() -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, never_dispatched: F, unused: bool,
) -> bool {
    if running_start_rule(kind, phase, true) {
        never_dispatched.ensures((), unused)
    } else {
        !unused
    }
}

pub open spec fn lone_hierarchy_rule(agent: bool, worktree: Option<bool>, alone: bool) -> bool {
    alone == (!agent && worktree == Some(false))
}

pub open spec fn exclusive_retirement_rule(
    original_task: bool, original_sandbox: Option<bool>, other_authority: Option<bool>, exclusive: bool,
) -> bool {
    exclusive == (original_task && original_sandbox == Some(true) && other_authority == Some(false))
}

pub open spec fn other_work_rule(found: Seq<bool>, places: usize, answer: OtherWork) -> bool {
    answer == if (exists|i: int| 0 <= i < found.len() && #[trigger] found[i]) {
        OtherWork::Held
    } else if found.len() < places {
        OtherWork::Read(found.len() as usize)
    } else {
        OtherWork::Free
    }
}

/// The Agent of a running start has one comparison.
#[verifier::prophetic]
pub open spec fn unused_start_answers<F: FnOnce() -> bool>(kind: MajorOpKind, phase: OpExecPhase, never_dispatched: F) -> bool {
    running_start_rule(kind, phase, true) ==> crate::rules::answers_one_result(never_dispatched)
}

pub open spec fn exclusive_bootstrap_rule(
    own: bool, authority: Option<bool>, sibling: Option<bool>, worktree: Option<bool>, exclusive: bool,
) -> bool {
    exclusive <==> own && authority == Some(false) && sibling == Some(false) && worktree == Some(false)
}

} // verus!

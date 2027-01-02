use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn repository_profile_rule(behavior: LifecycleBehavior, uses: bool) -> bool {
    uses <==> !(behavior is Legacy)
}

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
    exists|named: bool| #[trigger] repository_class_rule(failed.class, named) && (initial <==> {
        &&& failed.before is Preparing && failed.after is Failed
        &&& named && !(failed.source is Other)
        &&& failed.is_initial && !failed.was_ready
        &&& failed.profile_slot == Some(0u16)
    })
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
    original <==> names(recorded, sandbox_id) || (recorded is None && (other matches Some(found) && !found))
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
    if task.names_sandbox || task.names_workspace || task.repository is None {
        !own
    } else {
        exists|enabled: bool| #[trigger] repository_profile_rule(task.behavior, enabled) && (
            if enabled {
                if asks_connection(task, source) {
                    names_connected.ensures(((prepared_repository(source)->0).0, (task.connected->0).connected), own)
                        && !names_connected.ensures(((prepared_repository(source)->0).0, (task.connected->0).connected), !own)
                } else {
                    own <==> !(task.names_sandbox || task.names_workspace) && task.repository is Some && (
                        (source matches PreparedSource::Public(prepared) && public_pin_is_prepared(task, prepared))
                        || (source matches PreparedSource::Repository(url, reference) && requested_source_is_prepared(task, url, reference))
                    )
                }
            } else {
                !own
            }
        )
    }
}

pub open spec fn unreserved_rule(agent_recorded: bool, worktree: Option<bool>, free: bool) -> bool {
    free <==> (worktree matches Some(found) && !found) && !agent_recorded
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

pub open spec fn published_failure_rule(outcome: RepositoryPublicationOutcome, published: bool) -> bool {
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
        (None, _) => confirmed matches Ok(own) && own,
        (Some(_), Err(error)) => stored.ensures((), Err(error)),
        (Some(expected), Ok(own)) => {
            ||| !own && stored.ensures((), Ok(None))
            ||| exists|review: R| #[trigger] stored.ensures((), Ok(Some(review))) && same.ensures((&review, expected), own)
        },
    }
}

// This describes the BSON $or over the two exact field names. Neither field
// takes precedence: a row naming the Sandbox in either place vetoes it.
pub open spec fn repository_binding_names_sandbox(
    nested: Option<&str>, legacy: Option<&str>, sandbox: &str,
) -> bool {
    names(nested, sandbox) || names(legacy, sandbox)
}

pub open spec fn repository_authority_binding_veto(
    filter: OtherAuthorityFilter<'_>, nested: Option<&str>, legacy: Option<&str>,
) -> bool {
    filter matches OtherAuthorityFilter::BindingEither { sandbox, nested_field, legacy_field }
        && nested_field@ == "record.sandbox_id"@ && legacy_field@ == "sandbox_id"@
        && repository_binding_names_sandbox(nested, legacy, sandbox)
}

pub open spec fn repository_authority_filter_result(
    collection: OtherAuthorityCollection, sandbox: &str, workspace: &str,
    filter: OtherAuthorityFilter<'_>,
) -> bool {
    match collection {
        OtherAuthorityCollection::Workspaces => filter matches OtherAuthorityFilter::OtherWorkspace {
            sandbox: named, workspace: excluded, sandbox_field, id_field,
        } && named@ == sandbox@ && excluded@ == workspace@
            && sandbox_field@ == "sandbox_id"@ && id_field@ == "_id"@,
        OtherAuthorityCollection::ProviderBindings => filter matches OtherAuthorityFilter::BindingEither {
            sandbox: named, nested_field, legacy_field,
        } && named@ == sandbox@ && nested_field@ == "record.sandbox_id"@ && legacy_field@ == "sandbox_id"@
            && (forall|nested: Option<&str>, legacy: Option<&str>|
                #[trigger] repository_authority_binding_veto(filter, nested, legacy)
                    <==> repository_binding_names_sandbox(nested, legacy, sandbox)),
        OtherAuthorityCollection::ResourceShares
        | OtherAuthorityCollection::SandboxSessions
        | OtherAuthorityCollection::AgentReuseBindings => filter matches OtherAuthorityFilter::Named {
            sandbox: named, field,
        } && named@ == sandbox@ && field@ == "sandbox_id"@,
        OtherAuthorityCollection::WarmSandboxes | OtherAuthorityCollection::NativePrepared =>
            filter matches OtherAuthorityFilter::Named { sandbox: named, field }
                && named@ == sandbox@ && field@ == "_id"@,
    }
}

pub open spec fn repository_authority_successor(collection: OtherAuthorityCollection) -> Option<OtherAuthorityCollection> {
    match collection {
        OtherAuthorityCollection::Workspaces => Some(OtherAuthorityCollection::ProviderBindings),
        OtherAuthorityCollection::ProviderBindings => Some(OtherAuthorityCollection::ResourceShares),
        OtherAuthorityCollection::ResourceShares => Some(OtherAuthorityCollection::SandboxSessions),
        OtherAuthorityCollection::SandboxSessions => Some(OtherAuthorityCollection::AgentReuseBindings),
        OtherAuthorityCollection::AgentReuseBindings => Some(OtherAuthorityCollection::WarmSandboxes),
        OtherAuthorityCollection::WarmSandboxes => Some(OtherAuthorityCollection::NativePrepared),
        OtherAuthorityCollection::NativePrepared => None,
    }
}

pub open spec fn repository_authority_next_result<T, E>(
    collection: OtherAuthorityCollection, observed: Result<Option<T>, E>, next: OtherAuthorityNext<E>,
) -> bool {
    match observed {
        Err(error) => next == OtherAuthorityNext::Failed(error),
        Ok(Some(_)) => next is Veto,
        Ok(None) => match repository_authority_successor(collection) {
            Some(collection) => next == OtherAuthorityNext::Read(collection),
            None => next is Clear,
        },
    }
}

#[verifier::prophetic]
pub open spec fn exclusive_bootstrap_callback_bound<T, E, F: FnOnce() -> bool>(
    observed: ExclusiveBootstrapObservation<'_, T, E, F>,
) -> bool {
    if let ExclusiveBootstrapObservation::Workspace { owner, sandbox_owner, profile_slot, own_profile } = observed {
        owner@ == sandbox_owner@ && profile_slot == Some(0u16) ==> own_profile.requires(()) && one_late(own_profile)
    } else {
        !(observed is Workspace)
    }
}

#[verifier::prophetic]
pub open spec fn exclusive_bootstrap_next_result<T, E, F: FnOnce() -> bool>(
    observed: ExclusiveBootstrapObservation<'_, T, E, F>, next: ExclusiveBootstrapNext<'_, T, E>,
) -> bool {
    use ExclusiveBootstrapObservation as Observation;
    use ExclusiveBootstrapNext as Next;
    match observed {
        Observation::OperationRead(read) => match read {
            Ok(Some(row)) => next == Next::CheckOperation(row),
            Ok(None) => next is MissingOperation,
            Err(error) => next == Next::Failed(error),
        },
        Observation::Children(bootstrap) => {
            &&& next is ReadPurgedAgent || next is Refuse
            &&& bootstrap_children_rule(bootstrap, match next { Next::ReadPurgedAgent { sandbox, agent } => Some((sandbox, agent)), _ => None })
        },
        Observation::AgentRead(read) => match read {
            Ok(Some(row)) => next == Next::CheckAgent(row),
            Ok(None) => next is Refuse,
            Err(error) => next == Next::Failed(error),
        },
        Observation::Agent { agent, first } => {
            &&& next is ReadParent || next is Refuse
            &&& failed_agent_rule(agent, first, next is ReadParent)
        },
        Observation::ParentRead(read) => match read {
            Ok(Some(row)) => next == Next::CheckParent(row),
            Ok(None) => next is Refuse,
            Err(error) => next == Next::Failed(error),
        },
        Observation::Parent(parent) => {
            &&& next is ReadWorkspace || next is Refuse
            &&& idle_parent_rule(parent, next is ReadWorkspace)
        },
        Observation::WorkspaceRead(read) => match read {
            Ok(Some(row)) => next == Next::CheckWorkspace(row),
            Ok(None) => next is Refuse,
            Err(error) => next == Next::Failed(error),
        },
        Observation::Workspace { owner, sandbox_owner, profile_slot, own_profile } => {
            &&& next is ReadOtherAuthority || next is Refuse
            &&& own_workspace_rule(owner, sandbox_owner, profile_slot, own_profile, next is ReadOtherAuthority)
        },
        Observation::OtherAuthority(read) => match read {
            Ok(found) => (next is ReadSiblingAgent <==> !found) && (next is Refuse <==> found),
            Err(error) => next == Next::Failed(error),
        },
        Observation::SiblingAgent(read) => match read {
            Ok(found) => (next is ReadSiblingWorktree <==> found is None) && (next is Refuse <==> found is Some),
            Err(error) => next == Next::Failed(error),
        },
        Observation::SiblingWorktree(read) => match read {
            Ok(found) => (next is ReadWorktree <==> found is None) && (next is Refuse <==> found is Some),
            Err(error) => next == Next::Failed(error),
        },
        Observation::WorktreeRead(read) => match read {
            Ok(Some(row)) => next == Next::CheckWorktree(row),
            Ok(None) => next is Refuse,
            Err(error) => next == Next::Failed(error),
        },
        Observation::Worktree(worktree) => {
            &&& next is Retire || next is Refuse
            &&& removed_worktree_rule(worktree, next is Retire)
        },
    }
}


pub open spec fn repository_failed_message_rule<E>(observed: Option<FailedMessageObservation<'_, E>>, message: Option<FailedMessage<'_>>) -> bool {
    match observed {
        Some(observed) => (message matches Some(message) && message.state == observed.state && message.attempt == observed.attempt && (message.is_valid <==> observed.validation is Ok) && message.code == observed.code),
        None => message is None,
    }
}

} // verus!

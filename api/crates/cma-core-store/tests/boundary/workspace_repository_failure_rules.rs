use cma_core_store::sandbox_transactions::workspace_repository_failure_rules::*;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as State;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_sandbox_domain::OpExecPhase;

const AT: &str = "2026-12-31T00:00:00Z";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const URL: &str = "https://github.com/example/tools";

fn same(left: &u8, right: &u8) -> bool {
    left == right
}

fn child(status: WorktreeStatus) -> ChildWorktree<'static> {
    ChildWorktree {
        owner: "owner",
        parent_owner: "owner",
        sandbox_id: "sandbox",
        parent_id: "sandbox",
        workspace_id: "workspace",
        parent_workspace: "workspace",
        agent: Some("agent"),
        agent_id: "agent",
        status,
        base_commit: "",
    }
}

fn foreign(child: ChildWorktree<'static>) -> [ChildWorktree<'static>; 5] {
    [
        ChildWorktree {
            parent_owner: "other",
            ..child
        },
        ChildWorktree {
            parent_id: "other",
            ..child
        },
        ChildWorktree {
            parent_workspace: "other",
            ..child
        },
        ChildWorktree {
            agent: Some("other"),
            ..child
        },
        ChildWorktree {
            agent: None,
            ..child
        },
    ]
}

#[test]
fn only_a_legacy_task_has_no_profile() {
    use LifecycleBehavior::*;
    assert!(!uses_repository_profile(Legacy));
    for behavior in [
        PromptRepository,
        ManagedRepository,
        RepositoryChoice,
        PublicRepository,
    ] {
        assert!(uses_repository_profile(behavior));
    }
}

#[test]
fn only_a_first_repository_failure_ends_the_sandbox() {
    let first = FailedPreparation {
        class: "repository_clone_failed",
        before: WorkspaceStatus::Preparing,
        is_initial: true,
        was_ready: false,
        profile_slot: Some(0),
        source: PreparedSource::Repository(URL, None),
        after: WorkspaceStatus::Failed,
    };
    assert!(initial_preparation_failed(first));
    for kept in [
        FailedPreparation {
            class: "repository",
            ..first
        },
        FailedPreparation {
            before: WorkspaceStatus::Ready,
            ..first
        },
        FailedPreparation {
            is_initial: false,
            ..first
        },
        FailedPreparation {
            was_ready: true,
            ..first
        },
        FailedPreparation {
            profile_slot: Some(1),
            ..first
        },
        FailedPreparation {
            profile_slot: None,
            ..first
        },
        FailedPreparation {
            source: PreparedSource::Other,
            ..first
        },
        FailedPreparation {
            after: WorkspaceStatus::Preparing,
            ..first
        },
    ] {
        assert!(!initial_preparation_failed(kept));
    }
    assert!(initial_preparation_failed(FailedPreparation {
        source: PreparedSource::Public(PublicSource {
            url: URL,
            commit: COMMIT
        }),
        ..first
    }));
}

#[test]
fn only_a_class_with_the_whole_prefix_is_a_repository_failure() {
    for class in [
        "repository_",
        "repository_unavailable",
        "repository_\u{e9}",
        "",
        "repository",
        "repository-unavailable",
        "repositorx_unavailable",
        "xepository_unavailable",
        "Repository_unavailable",
        " repository_unavailable",
        "setup_failed",
    ] {
        assert_eq!(
            is_repository_failure(class),
            class.starts_with("repository_"),
            "{class}"
        );
    }
}

#[test]
fn a_changed_sandbox_is_kept() {
    let failed = FailedRuntime {
        binding: &1,
        bound_generation: Some(3),
        generation: 3,
        key_generation: 2,
    };
    let stored = StoredAllocation {
        owner: "owner",
        workspace_owner: "owner",
        sandbox_id: "sandbox",
        workspace_sandbox: "sandbox",
        status: SandboxStatus::Active,
        operation: None,
        provision_reserved: false,
        runtime: Some(&1),
        highest_generation: 3,
        key_generation: 2,
        workspace_profiles: 1,
    };
    assert!(allocation_is_unchanged(stored, failed, same, || true));
    assert!(!allocation_is_unchanged(stored, failed, same, || false));
    let creating = StoredAllocation {
        operation: Some((MajorOpKind::ProvisionSandbox, OpExecPhase::Executing)),
        ..stored
    };
    assert!(allocation_is_unchanged(creating, failed, same, || true));
    let unread = |_: &u8, _: &u8| -> bool { panic!("the runtime is asked last") };
    let paused = StoredAllocation {
        status: SandboxStatus::Paused,
        ..stored
    };
    assert!(!allocation_is_unchanged(paused, failed, unread, || true));
    assert!(!allocation_is_unchanged(
        StoredAllocation {
            provision_reserved: true,
            ..stored
        },
        failed,
        unread,
        || panic!("profile not reached")
    ));
    assert!(!allocation_is_unchanged(
        StoredAllocation {
            highest_generation: 4,
            ..stored
        },
        failed,
        unread,
        || true
    ));
    assert!(!allocation_is_unchanged(
        StoredAllocation {
            runtime: Some(&2),
            ..stored
        },
        failed,
        same,
        || panic!("profile not reached")
    ));
}

#[test]
fn an_unrecorded_sandbox_must_be_the_only_one() {
    assert!(is_original_allocation(Some("sandbox"), "sandbox", None));
    assert!(!is_original_allocation(
        Some("other"),
        "sandbox",
        Some(false)
    ));
    assert!(is_original_allocation(None, "sandbox", Some(false)));
    assert!(!is_original_allocation(None, "sandbox", Some(true)));
    assert!(!is_original_allocation(None, "sandbox", None));
}

#[test]
fn a_task_owns_the_source_it_asked_for() {
    let source = PublicSource {
        url: URL,
        commit: COMMIT,
    };
    let public = RepositoryTask {
        behavior: LifecycleBehavior::PublicRepository,
        owner: "owner",
        names_sandbox: false,
        names_workspace: false,
        repository: Some(URL),
        reference: None,
        has_message: false,
        public: Some(source),
        connected: None,
        commit: None,
    };
    let unread = |_: &str, _: &str| -> bool { panic!("only a connected pin is named") };
    assert!(task_prepared_source(
        public,
        PreparedSource::Public(source),
        unread
    ));
    for kept in [
        RepositoryTask {
            names_sandbox: true,
            ..public
        },
        RepositoryTask {
            names_workspace: true,
            ..public
        },
        RepositoryTask {
            repository: None,
            ..public
        },
        RepositoryTask {
            commit: Some(COMMIT),
            ..public
        },
        RepositoryTask {
            behavior: LifecycleBehavior::Legacy,
            ..public
        },
    ] {
        assert!(!task_prepared_source(
            kept,
            PreparedSource::Public(source),
            unread
        ));
    }
    assert!(!task_prepared_source(public, PreparedSource::Other, unread));
    let connected = RepositoryTask {
        behavior: LifecycleBehavior::RepositoryChoice,
        has_message: true,
        public: None,
        connected: Some(ConnectedSource {
            owner: "owner",
            repository: URL,
            connected: "example/tools",
            commit: COMMIT,
        }),
        commit: Some(COMMIT),
        ..public
    };
    let matches = |url: &str, repository: &str| url == format!("https://github.com/{repository}");
    assert!(task_prepared_source(
        connected,
        PreparedSource::Repository(URL, Some(COMMIT)),
        matches
    ));
    assert!(!task_prepared_source(
        connected,
        PreparedSource::Repository(URL, Some("other")),
        matches
    ));
    let requested = RepositoryTask {
        behavior: LifecycleBehavior::PromptRepository,
        connected: None,
        commit: None,
        reference: Some("main"),
        ..connected
    };
    assert!(task_prepared_source(
        requested,
        PreparedSource::Repository(URL, Some("main")),
        unread
    ));
    assert!(!task_prepared_source(
        requested,
        PreparedSource::Repository(URL, Some(COMMIT)),
        unread
    ));
}

#[test]
fn a_recorded_agent_or_a_left_worktree_keeps_the_sandbox() {
    assert!(hierarchy_is_unreserved(false, Some(false)));
    assert!(!hierarchy_is_unreserved(true, None));
    assert!(!hierarchy_is_unreserved(false, Some(true)));
    assert!(!hierarchy_is_unreserved(false, None));
}

#[test]
fn only_a_running_first_start_is_ended() {
    assert!(start_is_running(
        MajorOpKind::StartAgent,
        OpExecPhase::Executing
    ));
    assert!(!start_is_running(
        MajorOpKind::StartAgent,
        OpExecPhase::FencingRollback
    ));
    assert!(!start_is_running(
        MajorOpKind::PauseSandbox,
        OpExecPhase::Executing
    ));
}

#[test]
fn only_an_untouched_first_agent_is_ended() {
    let first = StartingAgent {
        owner: "owner",
        workspace_owner: "owner",
        sandbox_id: "sandbox",
        workspace_sandbox: "sandbox",
        workspace_id: "workspace",
        failed_workspace: "workspace",
        origin_operation: Some("operation"),
        operation_id: "operation",
        agent_id: "agent",
        recorded_agent: Some("agent"),
        status: AgentStatus::Starting,
        stop_requested: false,
        has_no_effects: true,
    };
    assert!(starting_agent_is_own(first));
    assert!(!starting_agent_is_own(StartingAgent {
        stop_requested: true,
        ..first
    }));
}

#[test]
fn only_the_asked_and_unsent_message_is_ended() {
    let queued = QueuedMessage {
        state: State::Queued,
        purpose: Some(MessagePurpose::Task),
        text: "task",
        attempt: 0,
        dispatch_generation: 0,
        was_fenced: false,
    };
    let unsent = |first| first_message_is_unsent(Some(first), Some("task"), None, false);
    assert!(unsent(queued));
    assert!(!first_message_is_unsent(
        Some(queued),
        Some("other"),
        None,
        false
    ));
    assert!(!first_message_is_unsent(None, Some("task"), None, false));
    for sent in [
        QueuedMessage {
            state: State::DispatchFenced,
            ..queued
        },
        QueuedMessage {
            purpose: None,
            ..queued
        },
        QueuedMessage {
            attempt: 1,
            ..queued
        },
        QueuedMessage {
            dispatch_generation: 1,
            ..queued
        },
        QueuedMessage {
            was_fenced: true,
            ..queued
        },
    ] {
        assert!(!unsent(sent));
    }
    let setup = QueuedMessage {
        purpose: Some(MessagePurpose::Setup),
        text: "setup",
        ..queued
    };
    assert!(first_message_is_unsent(
        Some(setup),
        None,
        Some("setup"),
        true
    ));
    assert!(!first_message_is_unsent(
        Some(setup),
        None,
        Some("setup"),
        false
    ));
}

#[test]
fn only_an_empty_worktree_is_ended() {
    let empty = child(WorktreeStatus::Creating);
    assert!(worktree_is_empty(empty));
    assert!(!worktree_is_empty(ChildWorktree {
        base_commit: COMMIT,
        ..empty
    }));
    assert!(!worktree_is_empty(child(WorktreeStatus::Ready)));
    assert!(foreign(empty)
        .into_iter()
        .all(|other| !worktree_is_empty(other)));
}

#[test]
fn a_failed_start_has_removed_its_worktree() {
    let removed = child(WorktreeStatus::Removed);
    assert!(worktree_is_removed(removed));
    assert!(!worktree_is_removed(child(WorktreeStatus::Creating)));
    assert!(foreign(removed)
        .into_iter()
        .all(|other| !worktree_is_removed(other)));
}

#[test]
fn a_changed_row_is_not_written() {
    assert!(row_is_held(1));
    assert!(!row_is_held(0) && !row_is_held(2));
}

#[test]
fn a_failed_start_names_its_own_children() {
    let first = FailedBootstrap {
        owner: "owner",
        operation_owner: "owner",
        names_sandbox: false,
        names_workspace: false,
        sandbox_id: Some("sandbox"),
        agent_id: Some("agent"),
    };
    assert_eq!(bootstrap_children(first), Some(("sandbox", "agent")));
    for foreign in [
        FailedBootstrap {
            operation_owner: "other",
            ..first
        },
        FailedBootstrap {
            names_sandbox: true,
            ..first
        },
        FailedBootstrap {
            names_workspace: true,
            ..first
        },
        FailedBootstrap {
            sandbox_id: None,
            ..first
        },
        FailedBootstrap {
            agent_id: None,
            ..first
        },
    ] {
        assert_eq!(bootstrap_children(foreign), None);
    }
}

#[test]
fn only_an_agent_that_never_ran_is_ended() {
    let agent = FailedAgent {
        origin_operation: Some("operation"),
        operation_id: "operation",
        owner: "owner",
        operation_owner: "owner",
        sandbox_id: "sandbox",
        recorded_sandbox: Some("sandbox"),
        agent_id: "agent",
        recorded_agent: Some("agent"),
        status: AgentStatus::Failed,
        has_failure: true,
        was_ready: false,
        has_generation: false,
        has_conversation: false,
        has_turn: false,
        has_operation: false,
        has_queue: false,
    };
    let first = FailedMessage {
        state: State::Failed,
        attempt: 0,
        is_valid: true,
        code: Some("agent_startup_failed"),
    };
    assert!(agent_failed_before_dispatch(agent, Some(first)));
    for ran in [
        FailedAgent {
            has_turn: true,
            ..agent
        },
        FailedAgent {
            has_operation: true,
            ..agent
        },
        FailedAgent {
            has_queue: true,
            ..agent
        },
    ] {
        assert!(!agent_failed_before_dispatch(ran, Some(first)));
    }
    for other in [
        FailedMessage {
            state: State::Queued,
            ..first
        },
        FailedMessage {
            attempt: 1,
            ..first
        },
        FailedMessage {
            is_valid: false,
            ..first
        },
        FailedMessage {
            code: None,
            ..first
        },
    ] {
        assert!(!agent_failed_before_dispatch(agent, Some(other)));
    }
}

#[test]
fn a_busy_or_shared_sandbox_is_kept() {
    let first = BootstrapParent {
        origin_operation: Some("operation"),
        operation_id: "operation",
        has_operation: false,
        provision_reserved: false,
        workspace_profiles: 1,
    };
    assert!(bootstrap_parent_is_idle(first));
    for kept in [
        BootstrapParent {
            origin_operation: Some("other"),
            ..first
        },
        BootstrapParent {
            origin_operation: None,
            ..first
        },
        BootstrapParent {
            has_operation: true,
            ..first
        },
        BootstrapParent {
            provision_reserved: true,
            ..first
        },
        BootstrapParent {
            workspace_profiles: 2,
            ..first
        },
        BootstrapParent {
            workspace_profiles: 0,
            ..first
        },
    ] {
        assert!(!bootstrap_parent_is_idle(kept));
    }
}

#[test]
fn only_the_first_profile_workspace_is_ended() {
    assert!(bootstrap_workspace_is_own(
        "owner",
        "owner",
        Some(0),
        || true
    ));
    assert!(!bootstrap_workspace_is_own(
        "owner",
        "owner",
        Some(0),
        || false
    ));
    for (owner, slot) in [("other", Some(0)), ("owner", Some(1)), ("owner", None)] {
        let unread = || -> bool { panic!("the profile is asked last") };
        assert!(!bootstrap_workspace_is_own(owner, "owner", slot, unread));
    }
}

#[test]
fn only_a_new_seal_ends_the_task() {
    assert!(seal_is_new(SealAnswer::Sealed));
    assert!(!seal_is_new(SealAnswer::Replayed) && !seal_is_new(SealAnswer::Retired(AT)));
}

#[test]
fn a_refused_failure_is_not_published() {
    assert!(failure_is_published(RepositoryPublicationOutcome::Applied));
    assert!(!failure_is_published(
        RepositoryPublicationOutcome::StaleFence
    ));
    assert!(!failure_is_published(
        RepositoryPublicationOutcome::Superseded
    ));
}

#[test]
fn a_retired_answer_names_its_purge() {
    assert_eq!(confirming_purge(SealAnswer::Retired(AT)), Some(AT));
    assert_eq!(confirming_purge(SealAnswer::Sealed), None);
    assert_eq!(confirming_purge(SealAnswer::Replayed), None);
}

#[test]
fn a_seal_is_read_back_with_its_receipt() {
    let read = |status, purge, answer| seal_readback(status, purge, answer, (&1, &1), same);
    let (retired_row, retiring) = (SandboxStatus::Retired, SandboxStatus::Retiring);
    assert_eq!(
        read(retired_row, Some(AT), SealAnswer::Sealed),
        SealReadback::Retired(AT)
    );
    assert_eq!(
        read(retired_row, None, SealAnswer::Sealed),
        SealReadback::Corrupt
    );
    assert_eq!(
        read(retiring, None, SealAnswer::Replayed),
        SealReadback::Unchanged
    );
    assert_eq!(
        read(retiring, Some(AT), SealAnswer::Retired(AT)),
        SealReadback::Corrupt
    );
    assert_eq!(
        read(retired_row, Some(AT), SealAnswer::Retired("other")),
        SealReadback::Corrupt
    );
    assert_eq!(
        seal_readback(retiring, None, SealAnswer::Sealed, (&1, &2), same),
        SealReadback::Corrupt
    );
}

#[test]
fn a_review_is_confirmed_by_its_own_row() {
    let own = |expected: Option<&u8>, stored: Result<Option<u8>, &'static str>| {
        review_is_confirmed(expected, move || stored, same)
    };
    assert_eq!(own(Some(&1), Ok(Some(1))), Ok(true));
    assert_eq!(own(Some(&1), Ok(Some(2))), Ok(false));
    assert_eq!(own(Some(&1), Ok(None)), Ok(false));
    assert_eq!(own(Some(&1), Err("unreadable")), Err("unreadable"));
    let unread = || -> Result<Option<u8>, &'static str> { panic!("no review was expected") };
    assert_eq!(review_is_confirmed(None, unread, same), Ok(true));
}

#[test]
fn every_authority_collection_has_its_exact_filter() {
    use OtherAuthorityCollection as Collection;
    assert_eq!(
        repository_authority_filter(Collection::Workspaces, "sbx", "wks"),
        OtherAuthorityFilter::OtherWorkspace {
            sandbox: "sbx",
            workspace: "wks",
            sandbox_field: "sandbox_id",
            id_field: "_id"
        }
    );
    assert_eq!(
        repository_authority_filter(Collection::ProviderBindings, "sbx", "wks"),
        OtherAuthorityFilter::BindingEither {
            sandbox: "sbx",
            nested_field: "record.sandbox_id",
            legacy_field: "sandbox_id"
        }
    );
    for collection in [
        Collection::ResourceShares,
        Collection::SandboxSessions,
        Collection::AgentReuseBindings,
    ] {
        assert_eq!(
            repository_authority_filter(collection, "sbx", "wks"),
            OtherAuthorityFilter::Named {
                sandbox: "sbx",
                field: "sandbox_id"
            }
        );
    }
    for collection in [Collection::WarmSandboxes, Collection::NativePrepared] {
        assert_eq!(
            repository_authority_filter(collection, "sbx", "wks"),
            OtherAuthorityFilter::Named {
                sandbox: "sbx",
                field: "_id"
            }
        );
    }
}

#[test]
fn first_other_authority_vetoes_all_later_queries() {
    use OtherAuthorityCollection as Collection;
    let all = [
        Collection::Workspaces,
        Collection::ProviderBindings,
        Collection::ResourceShares,
        Collection::SandboxSessions,
        Collection::AgentReuseBindings,
        Collection::WarmSandboxes,
        Collection::NativePrepared,
    ];
    for (index, collection) in all.into_iter().enumerate() {
        assert_eq!(
            repository_authority_next::<_, &str>(collection, Ok(Some(0))),
            OtherAuthorityNext::Veto
        );
        assert_eq!(
            repository_authority_next::<u8, _>(collection, Err("error")),
            OtherAuthorityNext::Failed("error")
        );
        let next = all
            .get(index + 1)
            .copied()
            .map_or(OtherAuthorityNext::Clear, OtherAuthorityNext::Read);
        assert_eq!(
            repository_authority_next::<u8, &str>(collection, Ok(None)),
            next
        );
    }
}

#[test]
fn exclusive_bootstrap_preserves_each_original_gate() {
    use ExclusiveBootstrapNext as Next;
    use ExclusiveBootstrapObservation as Observation;
    type Read<'a> = Observation<'a, u64, u64, fn() -> bool>;
    assert_eq!(
        exclusive_bootstrap_next(Read::OperationRead(Ok(Some(7)))),
        Next::CheckOperation(7)
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::OperationRead(Ok(None))),
        Next::MissingOperation
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::OperationRead(Err(19))),
        Next::Failed(19)
    );
    let children = FailedBootstrap {
        owner: "owner",
        operation_owner: "owner",
        names_sandbox: false,
        names_workspace: false,
        sandbox_id: Some("sandbox"),
        agent_id: Some("agent"),
    };
    assert_eq!(
        exclusive_bootstrap_next(Read::Children(children)),
        Next::ReadPurgedAgent {
            sandbox: "sandbox",
            agent: "agent"
        }
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::Children(FailedBootstrap {
            names_workspace: true,
            ..children
        })),
        Next::Refuse
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::AgentRead(Ok(Some(11)))),
        Next::CheckAgent(11)
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::AgentRead(Ok(None))),
        Next::Refuse
    );
    let failed = FailedAgent {
        origin_operation: Some("operation"),
        operation_id: "operation",
        owner: "owner",
        operation_owner: "owner",
        sandbox_id: "sandbox",
        recorded_sandbox: Some("sandbox"),
        agent_id: "agent",
        recorded_agent: Some("agent"),
        status: AgentStatus::Failed,
        has_failure: true,
        was_ready: false,
        has_generation: false,
        has_conversation: false,
        has_turn: false,
        has_operation: false,
        has_queue: false,
    };
    let first = FailedMessage {
        state: State::Failed,
        attempt: 0,
        is_valid: true,
        code: Some("agent_startup_failed"),
    };
    assert_eq!(
        exclusive_bootstrap_next(Read::Agent {
            agent: failed,
            first: Some(first)
        }),
        Next::ReadParent
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::Agent {
            agent: FailedAgent {
                has_queue: true,
                ..failed
            },
            first: Some(first)
        }),
        Next::Refuse
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::ParentRead(Ok(Some(13)))),
        Next::CheckParent(13)
    );
    let parent = BootstrapParent {
        origin_operation: Some("operation"),
        operation_id: "operation",
        has_operation: false,
        provision_reserved: false,
        workspace_profiles: 1,
    };
    assert_eq!(
        exclusive_bootstrap_next(Read::Parent(parent)),
        Next::ReadWorkspace
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::Parent(BootstrapParent {
            provision_reserved: true,
            ..parent
        })),
        Next::Refuse
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::WorkspaceRead(Ok(Some(17)))),
        Next::CheckWorkspace(17)
    );
    assert_eq!(
        exclusive_bootstrap_next::<u64, u64, _>(Observation::Workspace {
            owner: "owner",
            sandbox_owner: "owner",
            profile_slot: Some(0),
            own_profile: || true
        }),
        Next::ReadOtherAuthority
    );
    assert_eq!(
        exclusive_bootstrap_next::<u64, u64, _>(Observation::Workspace {
            owner: "other",
            sandbox_owner: "owner",
            profile_slot: Some(0),
            own_profile: || panic!("not asked")
        }),
        Next::Refuse
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::OtherAuthority(Ok(true))),
        Next::Refuse
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::OtherAuthority(Ok(false))),
        Next::ReadSiblingAgent
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::OtherAuthority(Err(23))),
        Next::Failed(23)
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::SiblingAgent(Ok(Some(29)))),
        Next::Refuse
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::SiblingAgent(Ok(None))),
        Next::ReadSiblingWorktree
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::SiblingWorktree(Ok(Some(31)))),
        Next::Refuse
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::SiblingWorktree(Ok(None))),
        Next::ReadWorktree
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::SiblingWorktree(Err(37))),
        Next::Failed(37)
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::WorktreeRead(Ok(Some(41)))),
        Next::CheckWorktree(41)
    );
    assert_eq!(
        exclusive_bootstrap_next(Read::WorktreeRead(Ok(None))),
        Next::Refuse
    );
    let tree = child(WorktreeStatus::Removed);
    assert_eq!(exclusive_bootstrap_next(Read::Worktree(tree)), Next::Retire);
    assert_eq!(
        exclusive_bootstrap_next(Read::Worktree(ChildWorktree {
            status: WorktreeStatus::Creating,
            ..tree
        })),
        Next::Refuse
    );
}

#[test]
fn failed_message_keeps_actual_validator_and_fields() {
    assert!(repository_failed_message::<u64>(None).is_none());
    for (state, attempt, validation, code, valid) in [
        (State::Failed, 0, Ok(()), Some("agent_startup_failed"), true),
        (
            State::Failed,
            0,
            Err(7u64),
            Some("agent_startup_failed"),
            false,
        ),
        (State::Queued, 9, Ok(()), None, true),
    ] {
        let message = repository_failed_message(Some(FailedMessageObservation {
            state,
            attempt,
            validation,
            code,
        }))
        .unwrap();
        assert_eq!(message.state, state);
        assert_eq!(message.attempt, attempt);
        assert_eq!(message.is_valid, valid);
        assert_eq!(message.code, code);
    }
}

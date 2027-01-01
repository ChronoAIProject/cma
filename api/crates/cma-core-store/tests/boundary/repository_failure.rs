use super::agent_log_transaction_scope::server;
use super::create_rollback::cold_startup;
use super::retained_revive_readback::unreachable_session;
use cma_core_store::agent_lifecycle_task::rules::{uses_repository_profile, LifecycleBehavior};
use cma_core_store::agent_lifecycle_task::{PublicRepositoryPin, RepositoryAccessPin};
use cma_core_store::agent_log_segments::transaction_scope::TransactionScope;
use cma_core_store::guarded::TransitionOutcome;
use cma_core_store::sandbox_transactions::repository_failure::rules::*;
use cma_core_store::sandbox_transactions::repository_failure::{
    child_fence_filter, claimed_task_filter, failed_before_dispatch, initial_failure,
    is_never_dispatched, is_new_seal, is_original_task, is_same_allocation, message_purpose,
    message_state, other_authorities, prepared_source, purged_agent_filter,
    qualify_retirement_seal, recorded_entry, seal_answer, seal_filter, task_filter, BootstrapCalls,
    BootstrapLease, RepositoryFailure, RepositoryFailureCalls, SealReadbackCalls, TaskOperation,
};
use cma_core_store::sandbox_transactions::retirement_seal::{RetirementOutcome, RetirementReceipt};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as State;
use layer2_core::ids::{WorkspaceId, WorkspaceProfileId};
use layer2_core::profiles::WorkspaceProfileRef;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementReceipt;
use layer2_core::sandbox::store::RepositoryPreparationRuntime;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentStatus, FirstMessageDelivery, FirstMessageFailure,
    FirstMessagePurpose, RuntimeBinding, Sandbox, SandboxStatus, SandboxStoreError, TypedFailure,
    Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorktreeStatus,
};
use layer2_core::{StoreError, SubjectId};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};
use serde::Deserialize;
use serde_json::json;

const AT: &str = "2026-12-31T00:00:00Z";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const URL: &str = "https://github.com/acme/tools";
const OPERATION: &str = "create:sbx_lifecycle";

fn same(left: &u8, right: &u8) -> bool {
    left == right
}

fn is_driver<T>(result: &Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Driver(_)))
}

fn runtime() -> RepositoryPreparationRuntime {
    RepositoryPreparationRuntime {
        binding: RuntimeBinding {
            boot_id: Some("boot".into()),
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            provision_generation: Some(3),
            bound_at: AT.into(),
        },
        generation: 3,
        key_generation: 1,
    }
}

/// The first Profile Workspace, still preparing a pinned repository.
fn workspace() -> Workspace {
    let mut workspace = super::checkpoint_receipt::workspace();
    workspace.id = WorkspaceId("wks_fixture".into());
    workspace.sandbox_id = cold_startup().0.id;
    workspace.owner = SubjectId::new("owner");
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    workspace.source = WorkspaceSource::RepositorySnapshot {
        url: URL.into(),
        reference: Some(COMMIT.into()),
        source_commit: None,
    };
    workspace.status = WorkspaceStatus::Preparing;
    workspace.ready_at = None;
    workspace
}

fn failed(before: &Workspace, class: &str) -> Workspace {
    Workspace {
        status: WorkspaceStatus::Failed,
        failed: Some(TypedFailure {
            class: class.into(),
            detail: "clone refused".into(),
        }),
        ..before.clone()
    }
}

/// The Sandbox that this operation created for its only Workspace.
fn sandbox() -> Sandbox {
    let mut sandbox = cold_startup().0;
    sandbox.hydrate_operation_lease(None);
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(runtime().binding);
    sandbox.lifecycle.runtime_generation_high_water = 3;
    sandbox.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        WorkspaceProfileId("wkp_fixture".into()),
        2,
    )];
    sandbox
}

fn starting() -> Agent {
    let mut agent = cold_startup().1.agent;
    agent.capabilities = Default::default();
    agent
}

fn ended() -> Agent {
    let mut agent = starting();
    agent.status = AgentStatus::Failed;
    agent.failure = Some(TypedFailure {
        class: "agent_runtime_rejected".into(),
        detail: "refused".into(),
    });
    let first = agent.conversation.first_message.as_mut().unwrap();
    first.state = FirstMessageDelivery::Failed;
    first.failed_at = Some(AT.into());
    first.failure =
        Some(FirstMessageFailure::new("agent_startup_failed", "refused", false, AT).unwrap());
    agent
}

fn operation() -> TaskOperation<'static> {
    TaskOperation {
        id: OPERATION,
        owner: "owner",
        sandbox_id: Some("sbx_lifecycle"),
        agent_id: Some("agt_fixture"),
        behavior: LifecycleBehavior::PromptRepository,
        names_sandbox: false,
        names_workspace: false,
        repository: Some((URL, Some("main"))),
        message: Some("Start work"),
        setup_message: None,
        public: None,
        connected: None,
        commit: Some(COMMIT),
    }
}

/// The stored operation of a test, which only names itself.
#[derive(Deserialize)]
struct Operation {
    #[serde(rename = "_id")]
    _id: String,
}

fn calls() -> RepositoryFailureCalls<(), Operation> {
    RepositoryFailureCalls {
        operation: |_| panic!("no operation was read"),
        claim: |_| panic!("no operation was read"),
        read_sandbox: |_| panic!("no Sandbox was read"),
        read_agent: |_| panic!("no Agent was read"),
        member: |_| None,
        seal: |_, _, _| panic!("nothing was prepared"),
    }
}

#[test]
fn only_a_legacy_task_has_no_profile() {
    use LifecycleBehavior::*;
    for behavior in [
        PromptRepository,
        ManagedRepository,
        RepositoryChoice,
        PublicRepository,
    ] {
        assert!(uses_repository_profile(behavior) && behavior.uses_repository_profile());
    }
    assert!(!uses_repository_profile(Legacy) && !Legacy.uses_repository_profile());
    assert_eq!(LifecycleBehavior::default(), Legacy);
}

#[test]
fn a_stored_task_keeps_its_names() {
    use LifecycleBehavior::*;
    for (behavior, name) in [
        (Legacy, "legacy"),
        (PromptRepository, "prompt_repository"),
        (ManagedRepository, "managed_repository"),
        (RepositoryChoice, "repository_choice"),
        (PublicRepository, "public_repository"),
    ] {
        assert_eq!(serde_json::to_value(behavior).unwrap(), json!(name));
        let read: LifecycleBehavior = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(read, behavior);
    }
    let public = json!({"url": URL, "commit": COMMIT});
    let pin: PublicRepositoryPin = serde_json::from_value(public.clone()).unwrap();
    assert_eq!(serde_json::to_value(&pin).unwrap(), public);
    let stored = json!({
        "owner": "owner", "repository": URL, "commit": COMMIT, "runtime_image": "image",
        "connection": {
            "selection": {"service": "github", "connection_id": "connection"},
            "requirement": "private_repository_read", "repository": "acme/tools",
        },
    });
    let pin: RepositoryAccessPin = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(serde_json::to_value(&pin).unwrap(), stored);
    for mut unknown in [public, stored] {
        unknown["other"] = json!(1);
        assert!(serde_json::from_value::<PublicRepositoryPin>(unknown.clone()).is_err());
        assert!(serde_json::from_value::<RepositoryAccessPin>(unknown).is_err());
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

    let before = workspace();
    let after = failed(&before, "repository_clone_failed");
    assert_eq!(
        initial_failure(&before, &after).as_deref(),
        Some("repository_clone_failed: clone refused")
    );
    assert_eq!(initial_failure(&before, &before), None);
    assert_eq!(
        initial_failure(&before, &failed(&before, "setup_failed")),
        None
    );
    let mut public = before.clone();
    public.source = WorkspaceSource::PublicRepositorySnapshot {
        url: URL.into(),
        commit: COMMIT.into(),
        source_commit: None,
    };
    assert!(initial_failure(&public, &after).is_some());
    let mut empty = before.clone();
    empty.source = WorkspaceSource::Empty;
    let mut resolved = before.clone();
    resolved.resolved_commit = Some(COMMIT.into());
    let mut second = before.clone();
    second.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
    let mut ready = before.clone();
    ready.ready_at = Some(AT.into());
    for kept in [empty, resolved, second, ready] {
        assert_eq!(initial_failure(&kept, &after), None);
    }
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
        let before = workspace();
        let after = failed(&before, class);
        assert_eq!(
            initial_failure(&before, &after).is_some(),
            class.starts_with("repository_"),
            "{class}"
        );
    }
}

#[test]
fn every_stored_source_keeps_its_meaning() {
    let public = WorkspaceSource::PublicRepositorySnapshot {
        url: URL.into(),
        commit: COMMIT.into(),
        source_commit: None,
    };
    let requested = WorkspaceSource::RepositorySnapshot {
        url: URL.into(),
        reference: Some(COMMIT.into()),
        source_commit: None,
    };
    let plain = WorkspaceSource::GitRepository {
        url: URL.into(),
        reference: Some(COMMIT.into()),
    };
    let pin = PublicRepositoryPin {
        url: URL.into(),
        commit: COMMIT.into(),
    };
    let public_task = TaskOperation {
        behavior: LifecycleBehavior::PublicRepository,
        public: Some(&pin),
        commit: None,
        ..operation()
    };
    // The source, whether its failure may end the Sandbox, and whether the
    // requested and the public task own it.
    for (source, snapshot, owned, owned_public) in [
        (public, true, false, true),
        (requested, true, true, false),
        (plain, false, false, false),
        (WorkspaceSource::Empty, false, false, false),
    ] {
        let mut before = workspace();
        before.source = source;
        let after = failed(&before, "repository_unavailable");
        assert_eq!(initial_failure(&before, &after).is_some(), snapshot);
        assert_eq!(is_original_task(operation(), &before), owned);
        assert_eq!(is_original_task(public_task, &before), owned_public);
        match prepared_source(&before.source) {
            PreparedSource::Public(source) => {
                assert_eq!((source.url, source.commit), (URL, COMMIT))
            }
            PreparedSource::Repository(url, reference) => {
                assert_eq!((url, reference), (URL, Some(COMMIT)));
            }
            PreparedSource::Other => assert!(!snapshot),
        }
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

    let (own, workspace, reported) = (sandbox(), workspace(), runtime());
    let is_same = |sandbox: &Sandbox| is_same_allocation(sandbox, &workspace, &reported);
    assert!(is_same(&own));
    let changes: [fn(&mut Sandbox); 9] = [
        |sandbox| sandbox.owner = SubjectId::new("other"),
        |sandbox| sandbox.id = layer2_core::SandboxId("other".into()),
        |sandbox| sandbox.status = SandboxStatus::Paused,
        |sandbox| sandbox.runtime = None,
        |sandbox| sandbox.runtime.as_mut().unwrap().boot_id = Some("other".into()),
        |sandbox| sandbox.lifecycle.runtime_generation_high_water = 4,
        |sandbox| sandbox.credential.key_generation = 2,
        |sandbox| sandbox.profile.content.workspace_profiles.clear(),
        |sandbox| {
            sandbox.profile.content.workspace_profiles[0] =
                WorkspaceProfileRef::new(WorkspaceProfileId("other".into()), 2);
        },
    ];
    for change in changes {
        let mut changed = own.clone();
        change(&mut changed);
        assert!(!is_same(&changed));
    }
    // An operation that is already rolling back is not the creation anymore.
    let mut fencing = own.clone();
    fencing.status = SandboxStatus::Provisioning;
    let lease = cold_startup().0.operation_lease().cloned();
    fencing.hydrate_operation_lease(lease.clone());
    assert!(!is_same(&fencing));
    let mut creating = lease.unwrap();
    creating.phase = OpExecPhase::Executing;
    fencing.hydrate_operation_lease(Some(creating));
    assert!(is_same(&fencing));
    let mut unnumbered = runtime();
    unnumbered.binding.provision_generation = None;
    assert!(!is_same_allocation(&own, &workspace, &unnumbered));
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

#[tokio::test]
async fn a_recorded_sandbox_needs_no_search() {
    let (_database, store, mut session) = unreachable_session().await;
    let mut sandbox = sandbox();
    let mut task = operation();
    let own = store
        .is_original_sandbox(&sandbox, task, &mut session)
        .await;
    assert!(own.unwrap());
    task.sandbox_id = Some("sbx_other");
    let foreign = store
        .is_original_sandbox(&sandbox, task, &mut session)
        .await;
    assert!(!foreign.unwrap());
    task.sandbox_id = None;
    let searched = store
        .is_original_sandbox(&sandbox, task, &mut session)
        .await;
    assert!(is_driver(&searched));
    // A manual Sandbox has no origin that could be looked up.
    sandbox.origin = layer2_core::sandbox::SandboxOrigin::Manual;
    let manual = store
        .is_original_sandbox(&sandbox, task, &mut session)
        .await;
    assert!(!manual.unwrap());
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

    let workspace = workspace();
    let task = operation();
    assert!(is_original_task(task, &workspace));
    // Without a resolved commit the Workspace keeps the requested reference.
    let unresolved = TaskOperation {
        commit: None,
        ..task
    };
    assert!(!is_original_task(unresolved, &workspace));
    let requested = TaskOperation {
        repository: Some((URL, Some(COMMIT))),
        ..unresolved
    };
    assert!(is_original_task(requested, &workspace));
    let silent = TaskOperation {
        message: None,
        ..task
    };
    assert!(!is_original_task(silent, &workspace));

    let pin: RepositoryAccessPin = serde_json::from_value(json!({
        "owner": "owner", "repository": URL, "commit": COMMIT, "runtime_image": "image",
        "connection": {
            "selection": {"service": "github", "connection_id": "connection"},
            "requirement": "private_repository_read", "repository": "acme/tools",
        },
    }))
    .unwrap();
    let choice = TaskOperation {
        behavior: LifecycleBehavior::RepositoryChoice,
        ..task
    };
    assert!(!is_original_task(choice, &workspace));
    let connected = |pin| {
        let task = TaskOperation {
            connected: Some(pin),
            ..choice
        };
        is_original_task(task, &workspace)
    };
    assert!(connected(&pin));
    let mut other = pin.clone();
    other.connection.repository = "acme/other".into();
    assert!(!connected(&other));

    let pin = PublicRepositoryPin {
        url: URL.into(),
        commit: COMMIT.into(),
    };
    let mut prepared = workspace.clone();
    prepared.source = WorkspaceSource::PublicRepositorySnapshot {
        url: URL.into(),
        commit: COMMIT.into(),
        source_commit: None,
    };
    let chosen = TaskOperation {
        public: Some(&pin),
        commit: None,
        ..choice
    };
    assert!(is_original_task(chosen, &prepared));
    assert!(!is_original_task(
        TaskOperation {
            commit: Some(COMMIT),
            ..chosen
        },
        &prepared
    ));
    prepared.source = WorkspaceSource::Empty;
    assert!(!is_original_task(chosen, &prepared));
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
    let (own, workspace) = (starting(), workspace());
    let ends = |agent: &Agent| is_never_dispatched(agent, &workspace, operation());
    assert!(ends(&own));
    let changes: [fn(&mut Agent); 9] = [
        |agent| agent.owner = SubjectId::new("other"),
        |agent| agent.sandbox_id = layer2_core::SandboxId("other".into()),
        |agent| agent.workspace_id = WorkspaceId("other".into()),
        |agent| agent.origin = layer2_core::sandbox::AgentOrigin::Manual,
        |agent| agent.id = layer2_core::ids::AgentId("other".into()),
        |agent| agent.status = AgentStatus::Ready,
        |agent| agent.conversation.runtime_generation = Some(1),
        |agent| agent.conversation.first_message = None,
        |agent| agent.conversation.first_message.as_mut().unwrap().attempt = 1,
    ];
    for change in changes {
        let mut changed = own.clone();
        change(&mut changed);
        assert!(!ends(&changed));
    }
    let unrecorded = TaskOperation {
        agent_id: None,
        ..operation()
    };
    assert!(is_never_dispatched(&own, &workspace, unrecorded));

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

    let mut agent = starting();
    let first = agent.conversation.first_message.as_mut().unwrap();
    first.purpose = Some(FirstMessagePurpose::Setup);
    let pin = PublicRepositoryPin {
        url: URL.into(),
        commit: COMMIT.into(),
    };
    let setup = TaskOperation {
        message: None,
        setup_message: Some("Start work"),
        public: Some(&pin),
        ..operation()
    };
    let ends = |task| is_never_dispatched(&agent, &workspace(), task);
    assert!(ends(setup));
    assert!(!ends(TaskOperation {
        public: None,
        ..setup
    }));
    assert!(!ends(TaskOperation {
        setup_message: Some("other"),
        ..setup
    }));
    assert!(!ends(operation()));
}

#[test]
fn every_stored_delivery_keeps_its_meaning() {
    for (stored, state) in [
        (FirstMessageDelivery::Queued, State::Queued),
        (FirstMessageDelivery::DispatchFenced, State::DispatchFenced),
        (FirstMessageDelivery::WriteConfirmed, State::WriteConfirmed),
        (
            FirstMessageDelivery::ExecutionObserved,
            State::ExecutionObserved,
        ),
        (FirstMessageDelivery::Completed, State::Completed),
        (FirstMessageDelivery::Failed, State::Failed),
        (
            FirstMessageDelivery::RecoveryRequired,
            State::RecoveryRequired,
        ),
    ] {
        assert_eq!(message_state(stored), state);
        // Only a queued message lets a starting Agent end, and only a failed
        // one an Agent whose start has failed.
        let mut agent = starting();
        agent.conversation.first_message.as_mut().unwrap().state = stored;
        assert_eq!(
            is_never_dispatched(&agent, &workspace(), operation()),
            state == State::Queued
        );
        let mut agent = ended();
        agent.conversation.first_message.as_mut().unwrap().state = stored;
        assert_eq!(
            failed_before_dispatch(&agent, operation()),
            state == State::Failed
        );
    }
}

#[test]
fn every_stored_purpose_keeps_its_meaning() {
    let pin = PublicRepositoryPin {
        url: URL.into(),
        commit: COMMIT.into(),
    };
    let setup = TaskOperation {
        message: None,
        setup_message: Some("Start work"),
        public: Some(&pin),
        ..operation()
    };
    for (stored, purpose) in [
        (Some(FirstMessagePurpose::Task), Some(MessagePurpose::Task)),
        (
            Some(FirstMessagePurpose::Setup),
            Some(MessagePurpose::Setup),
        ),
        (None, None),
    ] {
        assert_eq!(message_purpose(stored), purpose);
        let mut agent = starting();
        agent.conversation.first_message.as_mut().unwrap().purpose = stored;
        let ends = |task| is_never_dispatched(&agent, &workspace(), task);
        assert_eq!(ends(operation()), purpose == Some(MessagePurpose::Task));
        assert_eq!(ends(setup), purpose == Some(MessagePurpose::Setup));
    }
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
fn every_place_is_searched_for_other_work() {
    let places = other_authorities("s", "w").len();
    assert_eq!(other_work(&[], 0), OtherWork::Free);
    for read in 0..places {
        // Nothing was found yet, so the first unread place is next.
        assert_eq!(
            other_work(&vec![false; read], places),
            OtherWork::Read(read)
        );
        // Work in any place keeps the Sandbox, also when later places hold none.
        for held in 0..=read {
            let mut found = vec![false; read + 1];
            found[held] = true;
            assert_eq!(other_work(&found, places), OtherWork::Held);
        }
    }
    assert_eq!(other_work(&vec![false; places], places), OtherWork::Free);
}

#[tokio::test]
async fn a_retirement_stops_at_the_first_unread_row() {
    let (_database, store, mut session) = unreachable_session().await;
    let workspace = workspace();
    let other = store.has_other_authority(&workspace, &mut session).await;
    assert!(is_driver(&other));
    let read_agent = |_: &Document| panic!("no Agent was read");
    let fenced = store.fence_starting_hierarchy(&workspace, operation(), read_agent, &mut session);
    assert!(is_driver(&fenced.await));

    let expected = [
        ("workspaces", doc! {"sandbox_id": "s", "_id": {"$ne": "w"}}),
        (
            "provider_bindings",
            doc! {"$or": [{"record.sandbox_id": "s"}, {"sandbox_id": "s"}]},
        ),
        ("resource_shares", doc! {"sandbox_id": "s"}),
        ("sandbox_sessions", doc! {"sandbox_id": "s"}),
        ("agent_reuse_bindings", doc! {"sandbox_id": "s"}),
        ("warm_sandboxes", doc! {"_id": "s"}),
        ("native_prepared_sandboxes", doc! {"_id": "s"}),
    ];
    assert_eq!(other_authorities("s", "w"), expected);
}

#[test]
fn a_child_is_fenced_at_its_own_revision() {
    let filter = child_fence_filter("agent", 7, doc! {"op_lease": {"op_id": "a"}}).unwrap();
    assert_eq!(
        filter,
        doc! {
            "_id": "agent", "revision": 7_i64, "document_schema_version": 1_i64,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "op_lease": {"op_id": "a"},
        }
    );
    assert!(matches!(
        child_fence_filter("agent", u64::MAX, Document::new()),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(text)))
            if text.contains("repository cleanup child revision")
    ));
}

#[tokio::test]
async fn a_later_failure_reads_nothing() {
    // The transaction is open, but no row of this store can be read.
    let (_database, store, _session) = unreachable_session().await;
    let (client, _commands) = server().await;
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start_retirement(&mut session)
        .await
        .unwrap();
    let (before, runtime) = (workspace(), runtime());
    let failure = |failed| RepositoryFailure {
        before: &before,
        failed,
        runtime: &runtime,
        at: AT,
    };
    let later = failed(&before, "setup_failed");
    let calls = calls();
    let kept = store.settle_repository_failure(&(), &mut scope, failure(&later), &calls);
    assert_eq!(kept.await.unwrap(), None);
    // The first repository failure asks for its Sandbox, and an unread one seals nothing.
    let first = failed(&before, "repository_clone_failed");
    let unread = store.settle_repository_failure(&(), &mut scope, failure(&first), &calls);
    assert!(is_driver(&unread.await));
}

#[test]
fn a_task_fails_only_as_it_was_read() {
    let sandbox = sandbox();
    assert_eq!(
        task_filter(OPERATION, &sandbox),
        doc! {
            "_id": OPERATION, "document_schema_version": 1_i64, "owner": "owner",
            "$or": [{"sandbox_id": "sbx_lifecycle"}, {"sandbox_id": Bson::Null}],
            "status": {"$in": ["queued", "running", "waiting_for_connection"]},
        }
    );
    let claim = doc! {"status": "running", "lease_token": "token"};
    let unrecorded = TaskOperation {
        sandbox_id: None,
        ..operation()
    };
    for (task, recorded) in [
        (operation(), Bson::from("sbx_lifecycle")),
        (unrecorded, Bson::Null),
    ] {
        assert_eq!(
            claimed_task_filter(claim.clone(), task, "owner"),
            doc! {"$and": [
                claim.clone(),
                {"_id": OPERATION, "owner": "owner", "sandbox_id": recorded,
                 "document_schema_version": 1_i64},
            ]}
        );
    }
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
    let own = ended();
    assert!(failed_before_dispatch(&own, operation()));
    let changes: [fn(&mut Agent); 11] = [
        |agent| agent.owner = SubjectId::new("other"),
        |agent| agent.sandbox_id = layer2_core::SandboxId("other".into()),
        |agent| agent.id = layer2_core::ids::AgentId("other".into()),
        |agent| agent.origin = layer2_core::sandbox::AgentOrigin::Manual,
        |agent| agent.status = AgentStatus::Starting,
        |agent| agent.failure = None,
        |agent| agent.ready_at = Some(AT.into()),
        |agent| agent.conversation.runtime_generation = Some(1),
        |agent| agent.conversation.conversation_id = Some("conversation".into()),
        |agent| agent.conversation.first_message = None,
        |agent| {
            let first = agent.conversation.first_message.as_mut().unwrap();
            first.failure.as_mut().unwrap().code = "other".into();
        },
    ];
    for change in changes {
        let mut changed = own.clone();
        change(&mut changed);
        assert!(!failed_before_dispatch(&changed, operation()));
    }
    let unrecorded = TaskOperation {
        agent_id: None,
        ..operation()
    };
    assert!(!failed_before_dispatch(&own, unrecorded));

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
fn only_an_actual_new_seal_ends_the_task() {
    let purge = "2027-01-30T00:00:00Z";
    for (outcome, answer, ends) in [
        (
            RetirementOutcome::Sealed(receipt("retire")),
            SealAnswer::Sealed,
            true,
        ),
        (
            RetirementOutcome::Replayed(receipt("retire")),
            SealAnswer::Replayed,
            false,
        ),
        (retired(purge), SealAnswer::Retired(purge), false),
    ] {
        assert_eq!(seal_answer(&outcome), answer);
        assert_eq!(is_new_seal(&outcome), ends);
    }
}

#[test]
fn a_refused_failure_is_not_published() {
    assert!(failure_is_published(TransitionOutcome::Applied));
    assert!(!failure_is_published(TransitionOutcome::StaleFence));
}

#[tokio::test]
async fn an_unreachable_retirement_says_so() {
    let (_database, store, _session) = unreachable_session().await;
    let calls = BootstrapCalls {
        failure: calls(),
        live_claim: |_| panic!("no transaction was started"),
        diagnostic: |_, _, _| panic!("no Agent was read"),
        publish: |_, _, _| panic!("nothing was sealed"),
        notify: |_, _| panic!("nothing was committed"),
    };
    let owner = SubjectId::new("owner");
    let lease = BootstrapLease {
        id: OPERATION,
        token: "token",
        owner: &owner,
        error: "refused",
    };
    let retired = store.retire_failed_bootstrap(&(), lease, &calls).await;
    assert!(matches!(
        retired,
        Err(StoreError::Unavailable(text)) if text.starts_with("bootstrap retirement: ")
    ));
    assert_eq!(
        purged_agent_filter("sandbox", "agent"),
        doc! {
            "_id": "agent", "sandbox_id": "sandbox", "status": "failed",
            "startup_failure_receipt.purge_proof.kind": "agent_slot",
            "startup_failure_receipt.purge_proof.slot": "agent",
            "startup_failure_receipt.purge_proof.surviving_processes": 0_i64,
            "startup_failure_receipt.sandbox_event.sandbox_id": "sandbox",
            "op_lease.op_id": {"$exists": false},
        }
    );
}

#[test]
fn an_unreadable_log_entry_keeps_the_failure() {
    let entry: AgentLogEntry = serde_json::from_value(json!({
        "agent_id": "agt_fixture", "seq": 1, "appended_at": AT,
        "kind": {"type": "lifecycle_capacity_exhausted", "failure": {"class": "refused", "detail": "refused"}},
    }))
    .unwrap();
    let stored = serialize_to_bson(&entry).unwrap();
    let row = doc! {"startup_failure_receipt": {"agent_log": stored}};
    assert_eq!(recorded_entry(&row), Some(entry));
    for unreadable in [
        doc! {},
        doc! {"startup_failure_receipt": 1},
        doc! {"startup_failure_receipt": {}},
        doc! {"startup_failure_receipt": {"agent_log": {"seq": 1}}},
    ] {
        assert_eq!(recorded_entry(&unreadable), None);
    }
}

fn receipt(op_id: &str) -> RetirementReceipt {
    RetirementReceipt {
        sandbox_id: sandbox().id,
        owner: SubjectId::new("owner"),
        op_id: op_id.into(),
        op_fence: 2,
        accepted_at_ms: 5,
    }
}

fn retired(purge_after: &str) -> RetirementOutcome {
    RetirementOutcome::Retired {
        receipt: receipt("retire"),
        purge_after: purge_after.into(),
    }
}

/// Read a test row: its status and the operation of its seal.
fn read_seal(row: &Document) -> Result<(Sandbox, RetirementReceipt), SandboxStoreError> {
    let mut stored = sandbox();
    stored.status = match row.get_str("status").unwrap() {
        "retired" => SandboxStatus::Retired,
        "retiring" => SandboxStatus::Retiring,
        _ => SandboxStatus::Active,
    };
    Ok((stored, receipt(row.get_str("op").unwrap())))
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

    let sealed = || RetirementOutcome::Sealed(receipt("retire"));
    let qualify = |row: Document, outcome| {
        qualify_retirement_seal(&row, outcome, read_seal).map(|(outcome, _)| outcome)
    };
    let row = |status: &str| doc! {"status": status, "op": "retire", "purge_after": AT};
    assert_eq!(qualify(row("retiring"), sealed()).unwrap(), sealed());
    assert_eq!(qualify(row("retired"), sealed()).unwrap(), retired(AT));
    assert_eq!(qualify(row("retired"), retired(AT)).unwrap(), retired(AT));
    let undated = doc! {"status": "retired", "op": "retire"};
    let foreign = doc! {"status": "retiring", "op": "other"};
    for (row, outcome) in [
        (row("retired"), retired("later")),
        (row("retiring"), retired(AT)),
        (row("active"), sealed()),
        (undated, sealed()),
        (foreign, sealed()),
    ] {
        assert!(matches!(
            qualify(row, outcome),
            Err(SandboxStoreError::Corrupt(text))
                if text == "retirement readback disagrees with its receipt"
        ));
    }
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

fn review(batch: &str) -> ReviewedRetirementReceipt {
    ReviewedRetirementReceipt {
        batch_sha256: batch.repeat(64),
        member_sha256: "b".repeat(64),
        guard_sha256: "c".repeat(64),
        sandbox_id: sandbox().id,
        accepted_revision: 1,
        event_sequence: 1,
    }
}

#[tokio::test]
async fn a_seal_is_confirmed_by_its_own_row() {
    let sealed = || RetirementOutcome::Sealed(receipt("retire"));
    let seal = serialize_to_bson(&receipt("retire")).unwrap();
    let mut expected = doc! {
        "status": {"$in": ["retiring", "retired"]}, "_id": "sbx_lifecycle", "owner": "owner",
        "owner_slot_released": true, "retirement_seal.receipt": seal.clone(),
    };
    assert_eq!(seal_filter(&sealed(), None).unwrap(), expected);
    let reviewed = review("a");
    expected.insert(
        "reviewed_retirement_v1",
        serialize_to_bson(&reviewed).unwrap(),
    );
    assert_eq!(seal_filter(&sealed(), Some(&reviewed)).unwrap(), expected);
    assert_eq!(
        seal_filter(&retired(AT), None).unwrap(),
        doc! {
            "status": "retired", "purge_after": AT, "_id": "sbx_lifecycle", "owner": "owner",
            "owner_slot_released": true, "retirement_seal.receipt": seal,
        }
    );

    let (_database, store, _session) = unreachable_session().await;
    let calls = SealReadbackCalls::<Option<Document>> {
        read: |row, _| Box::pin(async move { Ok(row.clone()) }),
        read_seal,
        read_review: |row| Ok(row.get_str("review").ok().map(review)),
    };
    let row = |review: &str| Some(doc! {"status": "retiring", "op": "retire", "review": review});
    let confirm = |row: Option<Document>, reviewed: Option<ReviewedRetirementReceipt>| {
        let (store, calls, outcome) = (&store, &calls, sealed());
        async move {
            let confirmed = store.confirm_retirement_seal(&row, outcome, reviewed.as_ref(), calls);
            confirmed.await.unwrap().map(|(outcome, _)| outcome)
        }
    };
    assert_eq!(confirm(None, None).await, None);
    assert_eq!(confirm(row("a"), None).await, Some(sealed()));
    assert_eq!(confirm(row("a"), Some(review("a"))).await, Some(sealed()));
    assert_eq!(confirm(row("d"), Some(review("a"))).await, None);
    let unreviewed = Some(doc! {"status": "retiring", "op": "retire"});
    assert_eq!(confirm(unreviewed, Some(review("a"))).await, None);
}

#[test]
fn only_a_running_start_compares_its_agent() {
    let start = |kind, phase, never_dispatched| {
        let mut compared = 0;
        let unused = start_is_unused(kind, phase, || {
            compared += 1;
            never_dispatched
        });
        (unused, compared)
    };
    let running = (MajorOpKind::StartAgent, OpExecPhase::Executing);
    assert_eq!(start(running.0, running.1, true), (true, 1));
    assert_eq!(start(running.0, running.1, false), (false, 1));
    assert_eq!(
        start(running.0, OpExecPhase::FencingRollback, true),
        (false, 0)
    );
    assert_eq!(
        start(MajorOpKind::PauseSandbox, running.1, true),
        (false, 0)
    );
}

#[test]
fn another_row_keeps_the_hierarchy() {
    assert!(hierarchy_is_alone(false, Some(false)));
    assert!(!hierarchy_is_alone(true, None));
    assert!(!hierarchy_is_alone(true, Some(false)));
    assert!(!hierarchy_is_alone(false, Some(true)));
    assert!(!hierarchy_is_alone(false, None));
}

#[test]
fn a_retirement_needs_exclusive_custody() {
    assert!(retirement_is_exclusive(true, Some(true), Some(false)));
    for (task, sandbox, authority) in [
        (false, None, None),
        (false, Some(true), Some(false)),
        (true, Some(false), None),
        (true, None, Some(false)),
        (true, Some(true), Some(true)),
        (true, Some(true), None),
    ] {
        assert!(!retirement_is_exclusive(task, sandbox, authority));
    }
}

#[test]
fn a_bootstrap_needs_exclusive_custody() {
    let free = Some(false);
    let held = Some(true);
    assert!(bootstrap_is_exclusive(true, free, free, free));
    assert!(!bootstrap_is_exclusive(false, free, free, free));
    for other in [held, None] {
        assert!(!bootstrap_is_exclusive(true, other, free, free));
        assert!(!bootstrap_is_exclusive(true, free, other, free));
        assert!(!bootstrap_is_exclusive(true, free, free, other));
    }
}

//! Retire only the original allocation of a never-started repository task.

use cma_core_store::sandbox_transactions::workspace_repository_failure_rules as rules;
use cma_core_store::sandbox_transactions::workspace_repository_failure_rules::OtherAuthorityCollection as Authority;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::RepositoryPreparationRuntime, Agent, AgentOrigin,
    FirstMessageDelivery, FirstMessagePurpose, Sandbox, SandboxOrigin, Workspace, WorkspaceSource,
    Worktree,
};
use mongodb::{
    bson::{Bson, DateTime, Document},
    ClientSession, Collection,
};

use super::super::sandbox_mongo::record_bson;
use super::*;
use crate::store::agent_lifecycle_operations::{LifecycleBehavior, LifecycleRecord, COLLECTION};
use crate::store::native_retirement_action::REVIEWED_RECEIPT_FIELD;
use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementReceipt;

mod initial_agent;
pub(in crate::store) use initial_agent::exclusive_failed_bootstrap;
mod retire;
pub(in crate::store) use retire::{
    finish_repository_retirement, prepare_repository_retirement, settle,
    PreparedRepositoryRetirement,
};

// formal: blocked — Read the lost original allocation marker if needed. | Mongo origin query and retained lifecycle record | An explicit allocation names this Sandbox or refuses. Only an absent marker can qualify after the original-origin query finds no other Sandbox. | store::sandbox_operator_mongo_integration_tests::binding_custody::a_failed_repository_ends_its_sandbox_beside_an_unrelated_binding
async fn original_allocation(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    operation: &LifecycleRecord,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let recorded = operation.sandbox_id.as_deref();
    let other = match recorded {
        Some(_) => None,
        None => match super::super::sandbox_admission::origin_filter(
            sandbox.owner.as_str(),
            &sandbox.origin,
        ) {
            Some(mut origin) => {
                origin.insert("_id", doc! {"$ne": sandbox.id.as_str()});
                Some(find(&store.sandboxes, origin, session).await?.is_some())
            }
            None => None,
        },
    };
    Ok(rules::is_original_allocation(
        recorded,
        sandbox.id.as_str(),
        other,
    ))
}

// formal: blocked — Present the exact retained Sandbox and failure allocation. | Layer 2 Runtime binding equality and Workspace profile lookup | Only the original owner, Sandbox, generation, keys and sole profile qualify. | store::sandbox_transactions::repository_failure::allocation_tests::same_allocation_accepts_only_the_failed_owner_runtime_and_profile, store::sandbox_operator_mongo_integration_tests::binding_custody::a_failed_repository_ends_its_sandbox_beside_an_unrelated_binding
fn same_allocation(
    sandbox: &Sandbox,
    workspace: &Workspace,
    runtime: &RepositoryPreparationRuntime,
) -> bool {
    rules::allocation_is_unchanged(
        rules::StoredAllocation {
            owner: sandbox.owner.as_str(),
            workspace_owner: workspace.owner.as_str(),
            sandbox_id: sandbox.id.as_str(),
            workspace_sandbox: workspace.sandbox_id.as_str(),
            status: sandbox.status,
            operation: sandbox
                .in_flight_operation()
                .map(|lease| (lease.op_kind, lease.phase)),
            provision_reserved: sandbox.lifecycle.runtime_provision.is_some(),
            runtime: sandbox.runtime.as_ref(),
            highest_generation: sandbox.lifecycle.runtime_generation_high_water,
            key_generation: sandbox.credential.key_generation,
            workspace_profiles: sandbox.profile.content.workspace_profiles.len(),
        },
        rules::FailedRuntime {
            binding: &runtime.binding,
            bound_generation: runtime.binding.provision_generation,
            generation: runtime.generation,
            key_generation: runtime.key_generation,
        },
        |current, failed| current == failed,
        || workspace.origin_matches_sandbox_profile(sandbox),
    )
}

// formal: blocked — Borrow the original lifecycle request and repository pins. | Layer 2 Workspace source and lifecycle record | The public, connected and explicit-reference source cases accept only the exact original task. | store::sandbox_transactions::repository_failure::task_tests::original_repository_task_accepts_only_the_pinned_source, store::sandbox_operator_mongo_integration_tests::binding_custody::a_failed_repository_ends_its_sandbox_beside_an_unrelated_binding
fn original_repository_task(operation: &LifecycleRecord, workspace: &Workspace) -> bool {
    let request = &operation.input.request;
    let behavior = match operation.input.behavior {
        LifecycleBehavior::Legacy => rules::LifecycleBehavior::Legacy,
        LifecycleBehavior::PromptRepository => rules::LifecycleBehavior::PromptRepository,
        LifecycleBehavior::ManagedRepository => rules::LifecycleBehavior::ManagedRepository,
        LifecycleBehavior::RepositoryChoice => rules::LifecycleBehavior::RepositoryChoice,
        LifecycleBehavior::PublicRepository => rules::LifecycleBehavior::PublicRepository,
    };
    rules::task_prepared_source(
        rules::RepositoryTask {
            behavior,
            owner: &operation.owner,
            names_sandbox: request.sandbox_id.is_some(),
            names_workspace: request.workspace_id.is_some(),
            repository: request
                .repository
                .as_ref()
                .map(|repository| repository.url.as_str()),
            reference: request
                .repository
                .as_ref()
                .and_then(|repository| repository.reference.as_deref()),
            has_message: request.initial_message.is_some(),
            public: operation
                .public_repository
                .as_ref()
                .map(|pin| rules::PublicSource {
                    url: &pin.url,
                    commit: &pin.commit,
                }),
            connected: operation
                .repository_access_pin
                .as_ref()
                .map(|pin| rules::ConnectedSource {
                    owner: &pin.owner,
                    repository: &pin.repository,
                    connected: &pin.connection.repository,
                    commit: &pin.commit,
                }),
            commit: operation.repository_commit.as_deref(),
        },
        prepared_source(&workspace.source),
        |url, connected| url == format!("https://github.com/{connected}"),
    )
}

// formal: no decision — Borrow the exact stored source coordinates under their existing tags.
fn prepared_source(source: &WorkspaceSource) -> rules::PreparedSource<'_> {
    match source {
        WorkspaceSource::PublicRepositorySnapshot { url, commit, .. } => {
            rules::PreparedSource::Public(rules::PublicSource { url, commit })
        }
        WorkspaceSource::RepositorySnapshot { url, reference, .. } => {
            rules::PreparedSource::Repository(url, reference.as_deref())
        }
        WorkspaceSource::GitRepository { .. } | WorkspaceSource::Empty => {
            rules::PreparedSource::Other
        }
    }
}

// formal: blocked — Query the original authority collections in the repository failure transaction. | Mongo collection handles, BSON and ClientSession | The first matched row vetoes and the first reached driver error propagates. Only a successful empty read advances, and either stored binding field vetoes. | store::sandbox_operator_mongo_integration_tests::binding_custody::each_other_authority_collection_keeps_the_original_sandbox, store::sandbox_operator_mongo_integration_tests::binding_custody::a_failed_repository_keeps_a_sandbox_that_a_binding_names
async fn has_other_authority(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let mut requested = Authority::Workspaces;
    loop {
        let collection = match requested {
            Authority::Workspaces => &store.workspaces,
            Authority::ProviderBindings => &store.bindings.records,
            Authority::ResourceShares => &store.resource_shares,
            Authority::SandboxSessions => &store.sandbox_sessions,
            Authority::AgentReuseBindings => &store.agent_reuse_bindings,
            Authority::WarmSandboxes => &store.warm_sandboxes,
            Authority::NativePrepared => &store.native_prepared,
        };
        let filter = match rules::repository_authority_filter(
            requested,
            workspace.sandbox_id.as_str(),
            workspace.id.as_str(),
        ) {
            rules::OtherAuthorityFilter::OtherWorkspace {
                sandbox,
                workspace,
                sandbox_field,
                id_field,
            } => doc! {(sandbox_field): sandbox, (id_field): {"$ne": workspace}},
            rules::OtherAuthorityFilter::BindingEither {
                sandbox,
                nested_field,
                legacy_field,
            } => doc! {"$or": [{(nested_field): sandbox}, {(legacy_field): sandbox}]},
            rules::OtherAuthorityFilter::Named { sandbox, field } => doc! {(field): sandbox},
        };
        let answer = collection
            .find_one(filter)
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await;
        match rules::repository_authority_next(requested, answer) {
            rules::OtherAuthorityNext::Read(next) => requested = next,
            rules::OtherAuthorityNext::Veto => return Ok(true),
            rules::OtherAuthorityNext::Clear => return Ok(false),
            rules::OtherAuthorityNext::Failed(error) => return Err(ApplyError::Driver(error)),
        }
    }
}

/// Some(None) means the failed workspace has no Agent reservation yet.
// formal: blocked — Read and fence the exact unstarted hierarchy. | MongoDB reads, BSON codecs and guarded writes | Qualify only an unreserved hierarchy or the exact never-dispatched Agent and empty Worktree, then require both original child rows to match. | store::sandbox_operator_mongo_integration_tests::binding_custody::a_failed_repository_ends_its_sandbox_beside_an_unrelated_binding
async fn fence_starting_hierarchy(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    operation: &LifecycleRecord,
    session: &mut ClientSession,
) -> Result<Option<Option<String>>, ApplyError> {
    let sandbox = workspace.sandbox_id.as_str();
    let Some(agent_row) = find(&store.agents, doc! {"sandbox_id":sandbox}, session).await? else {
        let recorded = operation.agent_id.is_some();
        let worktree = if recorded {
            None
        } else {
            Some(
                find(&store.worktrees, doc! {"sandbox_id":sandbox}, session)
                    .await?
                    .is_some(),
            )
        };
        return Ok(rules::hierarchy_is_unreserved(recorded, worktree).then_some(None));
    };
    let agent = read_agent(&agent_row).map_err(ApplyError::Domain)?;
    let Some(stored_lease @ Bson::Document(_)) = agent_row.get("op_lease") else {
        return Ok(None);
    };
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(stored_lease.clone())
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if !rules::start_is_running(lease.op_kind, lease.phase)
        || !never_dispatched(&agent, workspace, operation)
        || find(
            &store.agents,
            doc! {"sandbox_id":sandbox, "_id":{"$ne":agent.id.as_str()}},
            session,
        )
        .await?
        .is_some()
        || find(
            &store.worktrees,
            doc! {"sandbox_id":sandbox, "_id":{"$ne":agent.worktree_id.as_str()}},
            session,
        )
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let document = find(
        &store.worktrees,
        doc! {"_id":agent.worktree_id.as_str()},
        session,
    )
    .await?;
    let Some(worktree) = document
        .as_ref()
        .map(read_worktree)
        .transpose()
        .map_err(ApplyError::Domain)?
    else {
        return Ok(None);
    };
    if !rules::worktree_is_empty(child_worktree(
        &worktree,
        &agent,
        (
            workspace.owner.as_str(),
            workspace.sandbox_id.as_str(),
            workspace.id.as_str(),
        ),
    )) {
        return Ok(None);
    }
    // Current control or Agent work must conflict with this teardown decision.
    for (collection, id, revision, custody) in [
        (
            &store.agents,
            agent.id.as_str(),
            agent.revision,
            doc! { "op_lease": stored_lease.clone() },
        ),
        (
            &store.worktrees,
            worktree.id.as_str(),
            worktree.revision,
            Document::new(),
        ),
    ] {
        let revision = signed(revision, "repository cleanup child revision")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?;
        let mut filter = doc! {
            "_id": id,
            "revision": revision,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "channel_reuse_cleanup_execution": { "$exists": false },
        };
        filter.extend(custody);
        let changed = collection
            .update_one(filter, doc! {"$inc":{"repository_cleanup_fence":1_i64}})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if !rules::row_is_held(changed.matched_count) {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(Some(Some(agent.id.to_string())))
}

// formal: blocked — Borrow the retained Agent and its exact first message. | Layer 2 Agent aggregate | The original starting Agent must have no runtime effect and the exact queued message must be untouched. | store::sandbox_transactions::repository_failure::task_tests::never_dispatched_accepts_only_the_unsent_original_message, store::sandbox_operator_mongo_integration_tests::binding_custody::a_failed_repository_ends_its_sandbox_beside_an_unrelated_binding
fn never_dispatched(agent: &Agent, workspace: &Workspace, operation: &LifecycleRecord) -> bool {
    let starting = rules::StartingAgent {
        owner: agent.owner.as_str(),
        workspace_owner: workspace.owner.as_str(),
        sandbox_id: agent.sandbox_id.as_str(),
        workspace_sandbox: workspace.sandbox_id.as_str(),
        workspace_id: agent.workspace_id.as_str(),
        failed_workspace: workspace.id.as_str(),
        origin_operation: agent_operation(agent),
        operation_id: &operation.id,
        agent_id: agent.id.as_str(),
        recorded_agent: operation.agent_id.as_deref(),
        status: agent.status,
        stop_requested: agent.requested_stop_reason.is_some(),
        has_no_effects: agent.has_no_runtime_effects(),
    };
    if !rules::starting_agent_is_own(starting) {
        return false;
    }
    let first = agent
        .conversation
        .first_message
        .as_ref()
        .map(|first| rules::QueuedMessage {
            state: message_state(first.state),
            purpose: first.purpose.map(|purpose| match purpose {
                FirstMessagePurpose::Setup => rules::MessagePurpose::Setup,
                FirstMessagePurpose::Task => rules::MessagePurpose::Task,
            }),
            text: &first.text,
            attempt: first.attempt,
            dispatch_generation: first.dispatch_generation,
            was_fenced: first.dispatch_fenced_at.is_some(),
        });
    rules::first_message_is_unsent(
        first,
        operation.input.request.initial_message.as_deref(),
        operation.input.setup_message.as_deref(),
        operation.public_repository.is_some(),
    )
}

// formal: no decision — Borrow the operation name supplied by a lifecycle Agent origin.
fn agent_operation(agent: &Agent) -> Option<&str> {
    match &agent.origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id),
        _ => None,
    }
}

// formal: no decision — Borrow the operation name supplied by a lifecycle Sandbox origin.
fn sandbox_operation(sandbox: &Sandbox) -> Option<&str> {
    match &sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id),
        _ => None,
    }
}

// formal: no decision — Borrow the Worktree and its expected Agent, Workspace and Sandbox coordinates.
fn child_worktree<'a>(
    worktree: &'a Worktree,
    agent: &'a Agent,
    (owner, sandbox, workspace): (&'a str, &'a str, &'a str),
) -> rules::ChildWorktree<'a> {
    rules::ChildWorktree {
        owner: worktree.owner.as_str(),
        parent_owner: owner,
        sandbox_id: worktree.sandbox_id.as_str(),
        parent_id: sandbox,
        workspace_id: worktree.workspace_id.as_str(),
        parent_workspace: workspace,
        agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
        agent_id: agent.id.as_str(),
        status: worktree.status,
        base_commit: &worktree.base_commit,
    }
}

// formal: no decision — Map each stored delivery state to its same-named Domain evidence.
fn message_state(state: FirstMessageDelivery) -> rules::FirstMessageDelivery {
    use rules::FirstMessageDelivery as State;
    match state {
        FirstMessageDelivery::Queued => State::Queued,
        FirstMessageDelivery::DispatchFenced => State::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed => State::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved => State::ExecutionObserved,
        FirstMessageDelivery::Completed => State::Completed,
        FirstMessageDelivery::Failed => State::Failed,
        FirstMessageDelivery::RecoveryRequired => State::RecoveryRequired,
    }
}

async fn find(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, ApplyError> {
    collection
        .find_one(filter)
        .session(session)
        .await
        .map_err(ApplyError::Driver)
}

impl MongoSandboxStore {
    pub(crate) async fn confirm_retirement_seal(
        &self,
        outcome: RetirementOutcome,
        reviewed: Option<&ReviewedRetirementReceipt>,
    ) -> Result<Option<RetirementOutcome>, SandboxStoreError> {
        self.confirm_retirement_seal_snapshot(outcome, reviewed)
            .await
            .map(|row| row.map(|(outcome, _)| outcome))
    }

    pub(crate) async fn confirm_retirement_seal_with_sandbox(
        &self,
        outcome: RetirementOutcome,
    ) -> Result<Option<(RetirementOutcome, Sandbox)>, SandboxStoreError> {
        self.confirm_retirement_seal_snapshot(outcome, None).await
    }

    // formal: blocked — Read and confirm the exact retirement seal. | Mongo majority read and BSON receipt codecs | Only the exact reviewed receipt, outcome and stored purge time qualify readback. | sandbox::worker_tests::native_suspension_tests::retirement_tests::mongo_contracts::retirement_wake_requires_an_exact_seal_after_an_unknown_commit
    async fn confirm_retirement_seal_snapshot(
        &self,
        outcome: RetirementOutcome,
        reviewed: Option<&ReviewedRetirementReceipt>,
    ) -> Result<Option<(RetirementOutcome, Sandbox)>, SandboxStoreError> {
        let mut filter = match rules::confirming_purge(seal_answer(&outcome)) {
            Some(purge_after) => doc! { "status": "retired", "purge_after": purge_after },
            None => doc! { "status": { "$in": ["retiring", "retired"] } },
        };
        let receipt = outcome.receipt();
        filter.extend(doc! {
            "_id": receipt.sandbox_id.as_str(), "owner": receipt.owner.as_str(),
            "owner_slot_released": true,
            "retirement_seal.receipt": record_bson(receipt).map_err(SandboxStoreError::Corrupt)?,
        });
        if let Some(reviewed) = reviewed {
            filter.insert(
                REVIEWED_RECEIPT_FIELD,
                record_bson(reviewed).map_err(SandboxStoreError::Corrupt)?,
            );
        }
        let Some(row) = self
            .read_retirement_receipt("retirement seal commit", filter)
            .await?
        else {
            return Ok(None);
        };
        if !rules::review_is_confirmed(
            reviewed,
            || Self::decode_reviewed_retirement_receipt(&row),
            |actual, expected| actual == expected,
        )? {
            return Ok(None);
        }
        qualify_retirement_snapshot_with_sandbox(&row, outcome).map(Some)
    }
}

/// Workspace reconciliation calls this on the parent in its own snapshot.
pub(super) fn qualify_retirement_snapshot(
    row: &Document,
    outcome: RetirementOutcome,
) -> Result<RetirementOutcome, SandboxStoreError> {
    qualify_retirement_snapshot_with_sandbox(row, outcome).map(|(outcome, _)| outcome)
}

// formal: blocked — Read the validated Sandbox and exact seal, then apply seal_readback using the validated purge timestamp. | BSON and legacy receipt representation | The row agreement proof binds the decoded purge timestamp to the exact column; the seal decision preserves the receipt or refuses. | sandbox::worker_tests::native_suspension_tests::retirement_tests::mongo_contracts::retirement_wake_requires_an_exact_seal_after_an_unknown_commit
fn qualify_retirement_snapshot_with_sandbox(
    row: &Document,
    outcome: RetirementOutcome,
) -> Result<(RetirementOutcome, Sandbox), SandboxStoreError> {
    let invalid =
        || SandboxStoreError::Corrupt("retirement readback disagrees with its receipt".into());
    let (sandbox, _, seal) = super::atomic_retire::Seal::read_snapshot(row)?;
    match rules::seal_readback(
        sandbox.status,
        sandbox.purge_after.as_deref(),
        seal_answer(&outcome),
        (&seal.receipt, outcome.receipt()),
        |actual, expected| actual == expected,
    ) {
        rules::SealReadback::Retired(purge_after) => Ok((
            RetirementOutcome::Retired {
                receipt: seal.receipt,
                purge_after: purge_after.into(),
            },
            sandbox,
        )),
        rules::SealReadback::Unchanged => Ok((outcome, sandbox)),
        rules::SealReadback::Corrupt => Err(invalid()),
    }
}

// formal: no decision — Keep the exact seal outcome and any observed purge timestamp.
fn seal_answer(outcome: &RetirementOutcome) -> rules::SealAnswer<'_> {
    match outcome {
        RetirementOutcome::Sealed(_) => rules::SealAnswer::Sealed,
        RetirementOutcome::Replayed(_) => rules::SealAnswer::Replayed,
        RetirementOutcome::Retired { purge_after, .. } => rules::SealAnswer::Retired(purge_after),
    }
}

#[cfg(test)]
mod allocation_tests {
    use super::same_allocation;
    use crate::store::agent_access_tools::fixtures::{self, sandbox, workspace};
    use layer2_core::ids::{SandboxId, SubjectId};
    use layer2_core::profiles::WorkspaceProfileRef;
    use layer2_core::sandbox::store::RepositoryPreparationRuntime;
    use layer2_core::sandbox::{RuntimeBinding, SandboxStatus, WorkspaceOrigin};
    use layer2_core::WorkspaceProfileId;

    fn matched() -> (
        layer2_core::sandbox::Sandbox,
        layer2_core::sandbox::Workspace,
        RepositoryPreparationRuntime,
    ) {
        let mut parent = sandbox("same");
        let mut child = workspace(&parent, "same");
        let binding = RuntimeBinding {
            boot_id: None,
            runtime_id: "runtime-same".into(),
            runtime_version: "image-same".into(),
            provision_generation: Some(4),
            bound_at: fixtures::NOW.into(),
        };
        parent.runtime = Some(binding.clone());
        parent.lifecycle.runtime_generation_high_water = 4;
        parent.credential.key_generation = 4;
        parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
            child.profile.id.clone(),
            child.profile.revision,
        )];
        child.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
        let runtime = RepositoryPreparationRuntime {
            binding,
            generation: 4,
            key_generation: 4,
        };
        (parent, child, runtime)
    }

    #[test]
    fn same_allocation_accepts_only_the_failed_owner_runtime_and_profile() {
        let (parent, child, runtime) = matched();
        assert!(same_allocation(&parent, &child, &runtime));

        let mut other_owner = child.clone();
        other_owner.owner = SubjectId("other-owner".into());
        assert!(!same_allocation(&parent, &other_owner, &runtime));

        let mut other_sandbox = child.clone();
        other_sandbox.sandbox_id = SandboxId("sbx_other".into());
        assert!(!same_allocation(&parent, &other_sandbox, &runtime));

        let mut other_binding = runtime.clone();
        other_binding.binding.runtime_id = "runtime-other".into();
        assert!(!same_allocation(&parent, &child, &other_binding));

        let mut later_generation = runtime.clone();
        later_generation.generation = 5;
        assert!(!same_allocation(&parent, &child, &later_generation));

        let mut zero = runtime.clone();
        zero.generation = 0;
        zero.binding.provision_generation = Some(0);
        let mut zero_parent = parent.clone();
        zero_parent.runtime = Some(zero.binding.clone());
        zero_parent.lifecycle.runtime_generation_high_water = 0;
        assert!(!same_allocation(&zero_parent, &child, &zero));

        let mut other_key = runtime.clone();
        other_key.key_generation = 9;
        assert!(!same_allocation(&parent, &child, &other_key));

        let mut wrong_revision = child.clone();
        wrong_revision.profile.revision = 2;
        assert!(!same_allocation(&parent, &wrong_revision, &runtime));

        let mut wrong_profile = child.clone();
        wrong_profile.profile.id = WorkspaceProfileId("wkp_other".into());
        assert!(!same_allocation(&parent, &wrong_profile, &runtime));

        let mut two_profiles = parent.clone();
        two_profiles
            .profile
            .content
            .workspace_profiles
            .push(WorkspaceProfileRef::new(
                WorkspaceProfileId("wkp_second".into()),
                1,
            ));
        assert!(!same_allocation(&two_profiles, &child, &runtime));

        let mut paused = parent.clone();
        paused.status = SandboxStatus::Paused;
        assert!(!same_allocation(&paused, &child, &runtime));

        let mut missing_runtime = parent.clone();
        missing_runtime.runtime = None;
        assert!(!same_allocation(&missing_runtime, &child, &runtime));
    }
}

#[cfg(test)]
mod task_tests {
    use super::{never_dispatched, original_repository_task};
    use crate::store::agent_access_tools::fixtures::{self, sandbox, workspace};
    use crate::store::agent_lifecycle_operations::{
        LifecycleBehavior, LifecycleInput, LifecycleRecord, PublicRepositoryPin, RepositoryAccessPin,
    };
    use layer1_public::rest::{AgentLifecycleCreateRequest, AgentLifecycleRepository};
    use layer2_core::sandbox::command_test_support;
    use layer2_core::sandbox::{
        Agent, AgentOrigin, AgentStatus, FirstMessageDelivery, FirstMessagePurpose, FirstMessageRecord,
        InitialServiceConnection, RepositoryCredentialRequirement, ServiceConnectionSelection,
        Workspace, WorkspaceSource,
    };
    use layer2_core::ServiceId;
    use mongodb::bson::{doc, Bson, DateTime};

    const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER_COMMIT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn input(
        behavior: LifecycleBehavior,
        repository_url: &str,
        message: Option<&str>,
    ) -> LifecycleInput {
        LifecycleInput {
            behavior,
            managed_agent_instructions: None,
            setup_message: None,
            request: AgentLifecycleCreateRequest {
                name: "Repository task".into(),
                title_mode: None,
                initial_message: message.map(str::to_string),
                template: None,
                desktop: false,
                machine_included: false,
                workspace_id: None,
                sandbox_id: None,
                image: None,
                repository: Some(AgentLifecycleRepository {
                    url: repository_url.into(),
                    reference: None,
                    operation: None,
                    connection_id: None,
                }),
                profile: None,
            },
            resolved_image: None,
            capacity: None,
            sandbox_availability: Default::default(),
            capabilities: Vec::new(),
            actor: None,
        }
    }

    fn record(input: LifecycleInput) -> LifecycleRecord {
        let now = DateTime::now();
        let row = doc! {
            "_id": "op_repository_task",
            "owner": "owner",
            "key": "repository-task",
            "input": mongodb::bson::serialize_to_bson(&input).unwrap(),
            "status": "running",
            "phase": "sandbox_ready",
            "events": [],
            "agent_id": Bson::Null,
            "error": Bson::Null,
            "lease_expires_at": now,
            "created_at": now,
            "updated_at": now,
            "document_schema_version": crate::store::schema::DOCUMENT_SCHEMA_VERSION,
        };
        mongodb::bson::deserialize_from_document(row).unwrap()
    }

    fn connected_pin(owner: &str, repository: &str, connected: &str) -> RepositoryAccessPin {
        RepositoryAccessPin {
            owner: owner.into(),
            repository: repository.into(),
            commit: COMMIT.into(),
            runtime_image: "image-same".into(),
            connection: InitialServiceConnection {
                selection: ServiceConnectionSelection {
                    service: ServiceId::new("github"),
                    connection_id: "conn-1".into(),
                },
                requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
                repository: connected.into(),
            },
        }
    }

    #[test]
    fn original_repository_task_accepts_only_the_pinned_source() {
        let parent = sandbox("task");
        let mut child = workspace(&parent, "task");
        let public_url = "https://github.com/example/project";
        child.source = WorkspaceSource::PublicRepositorySnapshot {
            url: public_url.into(),
            commit: COMMIT.into(),
            source_commit: None,
        };
        let mut public_operation = record(input(
            LifecycleBehavior::PublicRepository,
            public_url,
            Some("Inspect the repository"),
        ));
        public_operation.public_repository = Some(PublicRepositoryPin {
            url: public_url.into(),
            commit: COMMIT.into(),
        });
        assert!(original_repository_task(&public_operation, &child));

        let mut other_commit = child.clone();
        other_commit.source = WorkspaceSource::PublicRepositorySnapshot {
            url: public_url.into(),
            commit: OTHER_COMMIT.into(),
            source_commit: None,
        };
        assert!(!original_repository_task(&public_operation, &other_commit));

        let mut named_sandbox = public_operation.clone();
        named_sandbox.input.request.sandbox_id = Some(parent.id.as_str().to_string());
        assert!(!original_repository_task(&named_sandbox, &child));

        let connected_url = "https://github.com/example/private";
        let connected_name = "example/private";
        let mut connected = child.clone();
        connected.source = WorkspaceSource::RepositorySnapshot {
            url: connected_url.into(),
            reference: Some(COMMIT.into()),
            source_commit: None,
        };
        let mut connected_operation = record(input(
            LifecycleBehavior::RepositoryChoice,
            connected_url,
            Some("Inspect the repository"),
        ));
        connected_operation.repository_access_pin = Some(connected_pin(
            "owner",
            connected_url,
            connected_name,
        ));
        connected_operation.repository_commit = Some(COMMIT.into());
        assert!(original_repository_task(&connected_operation, &connected));

        let mut other_host = connected.clone();
        other_host.source = WorkspaceSource::RepositorySnapshot {
            url: "https://gitlab.com/example/private".into(),
            reference: Some(COMMIT.into()),
            source_commit: None,
        };
        assert!(!original_repository_task(
            &connected_operation,
            &other_host
        ));

        let mut other_owner = connected_operation.clone();
        other_owner.owner = "other-owner".into();
        assert!(!original_repository_task(&other_owner, &connected));

        connected.source = WorkspaceSource::Empty;
        assert!(!original_repository_task(&connected_operation, &connected));
    }

    fn starting_agent(workspace: &Workspace) -> Agent {
        let mut agent = command_test_support::agent(
            "agt_dispatch",
            "wkt_dispatch",
            workspace.id.as_str(),
            workspace.sandbox_id.as_str(),
            workspace.owner.as_str(),
            AgentStatus::Starting,
        );
        agent.origin = AgentOrigin::Lifecycle {
            operation_id: "op_repository_task".into(),
        };
        agent.conversation.first_message = Some(
            FirstMessageRecord::new(
                "op_repository_task",
                "Inspect the repository",
                fixtures::NOW,
            )
            .unwrap(),
        );
        agent
    }

    #[test]
    fn never_dispatched_accepts_only_the_unsent_original_message() {
        let parent = sandbox("dispatch");
        let child = workspace(&parent, "dispatch");
        let operation = record(input(
            LifecycleBehavior::PublicRepository,
            "https://github.com/example/project",
            Some("Inspect the repository"),
        ));
        let agent = starting_agent(&child);
        assert!(never_dispatched(&agent, &child, &operation));

        let mut other_text = agent.clone();
        other_text
            .conversation
            .first_message
            .as_mut()
            .unwrap()
            .text = "other task".into();
        assert!(!never_dispatched(&other_text, &child, &operation));

        let mut setup_purpose = agent.clone();
        setup_purpose
            .conversation
            .first_message
            .as_mut()
            .unwrap()
            .purpose = Some(FirstMessagePurpose::Setup);
        assert!(!never_dispatched(&setup_purpose, &child, &operation));

        let mut fenced = agent.clone();
        fenced
            .conversation
            .first_message
            .as_mut()
            .unwrap()
            .state = FirstMessageDelivery::DispatchFenced;
        assert!(!never_dispatched(&fenced, &child, &operation));

        let mut attempted = agent.clone();
        attempted
            .conversation
            .first_message
            .as_mut()
            .unwrap()
            .attempt = 1;
        assert!(!never_dispatched(&attempted, &child, &operation));

        let mut stamped = agent.clone();
        stamped
            .conversation
            .first_message
            .as_mut()
            .unwrap()
            .dispatch_fenced_at = Some(fixtures::NOW.into());
        assert!(!never_dispatched(&stamped, &child, &operation));

        let mut ready = agent.clone();
        ready.status = AgentStatus::Ready;
        assert!(!never_dispatched(&ready, &child, &operation));

        let mut manual = agent.clone();
        manual.origin = AgentOrigin::Manual;
        assert!(!never_dispatched(&manual, &child, &operation));

        let mut other_agent = operation.clone();
        other_agent.agent_id = Some("agt_other".into());
        assert!(!never_dispatched(&agent, &child, &other_agent));

        let mut missing = agent.clone();
        missing.conversation.first_message = None;
        assert!(!never_dispatched(&missing, &child, &operation));

        let mut setup_operation = operation.clone();
        setup_operation.input.request.initial_message = None;
        setup_operation.input.setup_message = Some("Prepare the checkout".into());
        setup_operation.public_repository = Some(PublicRepositoryPin {
            url: "https://github.com/example/project".into(),
            commit: COMMIT.into(),
        });
        let mut setup_agent = agent.clone();
        let mut setup_message = FirstMessageRecord::new(
            "op_repository_task",
            "Prepare the checkout",
            fixtures::NOW,
        )
        .unwrap();
        setup_message.purpose = Some(FirstMessagePurpose::Setup);
        setup_agent.conversation.first_message = Some(setup_message);
        assert!(never_dispatched(&setup_agent, &child, &setup_operation));

        setup_operation.public_repository = None;
        assert!(!never_dispatched(&setup_agent, &child, &setup_operation));
    }
}

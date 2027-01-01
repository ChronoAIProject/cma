//! Retire only the original allocation of a never-started repository task.
//!
//! The stored operation, the seal of the Sandbox and the publication of a
//! failed creation belong to other owners. They are passed as functions and run
//! in the same session at their original place.

use super::{conflict, ApplyError};
use crate::agent_lifecycle_task::{LifecycleBehavior, PublicRepositoryPin, RepositoryAccessPin};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::sandbox_storage::admission_replay::origin_filter;
use crate::worktrees::read_worktree;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use cma_kit_mongo::{record_bson, signed};
use cma_sandbox_domain::first_message_shape;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementReceipt;
use layer2_core::sandbox::store::{RepositoryPreparationRuntime, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentOrigin, FirstMessageDelivery, FirstMessagePurpose, Sandbox, SandboxOrigin,
    Workspace, WorkspaceSource, Worktree,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::{ClientSession, Collection};

use super::retirement_seal::{RetireRequest, RetirementOutcome, RetirementReceipt};

mod initial_agent;
mod retire;
#[doc(hidden)]
pub mod rules;
pub use initial_agent::{
    bootstrap_unavailable, failed_before_dispatch, purged_agent_filter, recorded_entry,
    BootstrapCalls, BootstrapFailure, BootstrapLease,
};
pub use retire::{claimed_task_filter, initial_failure, task_filter, RepositoryFailure};
use rules::{
    allocation_is_unchanged, confirming_purge, hierarchy_is_alone, hierarchy_is_unreserved,
    is_original_allocation, other_work, review_is_confirmed, row_is_held, seal_is_new,
    seal_readback, start_is_unused, starting_agent_is_unsent, task_prepared_source,
    worktree_is_empty, ChildWorktree, ConnectedSource, FailedRuntime, MessagePurpose, OtherWork,
    PreparedSource, PublicSource, QueuedMessage, RepositoryTask, SealAnswer, SealReadback,
    StartingAgent, StoredAllocation,
};

const OPERATIONS: &str = "agent_lifecycle_operations";
const REVIEW: &str = "reviewed_retirement_v1";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;
type Decoder<T> = fn(&Document) -> Result<T, SandboxStoreError>;

/// What a retirement needs to know about the stored operation.
#[derive(Debug, Clone, Copy)]
pub struct TaskOperation<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox_id: Option<&'a str>,
    pub agent_id: Option<&'a str>,
    pub behavior: LifecycleBehavior,
    /// The request names an existing Sandbox.
    pub names_sandbox: bool,
    /// The request names an existing Workspace.
    pub names_workspace: bool,
    /// The requested repository and its reference.
    pub repository: Option<(&'a str, Option<&'a str>)>,
    pub message: Option<&'a str>,
    pub setup_message: Option<&'a str>,
    pub public: Option<&'a PublicRepositoryPin>,
    pub connected: Option<&'a RepositoryAccessPin>,
    pub commit: Option<&'a str>,
}

/// The decoders of this store and the steps of other owners. `O` is the stored
/// operation.
pub struct RepositoryFailureCalls<S, O> {
    pub operation: for<'a> fn(&'a O) -> TaskOperation<'a>,
    /// The claim of the operation as it was read.
    pub claim: fn(&O) -> Document,
    pub read_sandbox: Decoder<Sandbox>,
    pub read_agent: Decoder<Agent>,
    /// The member that signs the retirement, when this process has a name.
    pub member: fn(&S) -> Option<&str>,
    /// Seal the Sandbox in the transaction of the caller.
    pub seal: for<'a, 's> fn(
        &'a S,
        &'a mut TransactionScope<'s>,
        &'a RetireRequest<'a>,
    ) -> Step<'a, RetirementOutcome>,
}

/// How a stored seal is read back.
pub struct SealReadbackCalls<S> {
    /// Read the one row that matches, within the bound of a reconciliation.
    pub read:
        for<'a> fn(&'a S, Document) -> BoxFuture<'a, Result<Option<Document>, SandboxStoreError>>,
    pub read_seal: Decoder<(Sandbox, RetirementReceipt)>,
    pub read_review: Decoder<Option<ReviewedRetirementReceipt>>,
}

impl CoreStore {
    // formal: no decision — Name the collection of the lifecycle operations.
    fn lifecycle_rows<O: Send + Sync>(&self) -> Collection<O> {
        self.database().collection(OPERATIONS)
    }

    // formal: no decision — Construct the majority handle of one collection by its name.
    fn retired_child_rows(&self, name: &str) -> Collection<Document> {
        cma_kit_mongo::majority_collection(self.database(), name)
    }

    #[doc(hidden)]
    // formal: blocked — Look for another Sandbox with the same origin only when the operation names none. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::repository_failure::rules::is_original_allocation. | repository_failure::a_recorded_sandbox_needs_no_search
    pub async fn is_original_sandbox(
        &self,
        sandbox: &Sandbox,
        operation: TaskOperation<'_>,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let other = match operation.sandbox_id {
            Some(_) => None,
            // Sandbox admission already recorded this owned lifecycle origin with its
            // replay metadata. The operation marker can lag the actual allocation.
            None => match origin_filter(sandbox.owner.as_str(), &sandbox.origin) {
                Some(mut origin) => {
                    origin.insert("_id", doc! {"$ne": sandbox.id.as_str()});
                    Some(find(&self.sandboxes(), origin, session).await?.is_some())
                }
                None => None,
            },
        };
        Ok(is_original_allocation(
            operation.sandbox_id,
            sandbox.id.as_str(),
            other,
        ))
    }

    #[doc(hidden)]
    // formal: blocked — Read one row of each other collection that may hold work for this Sandbox. The first one found ends the reads. | MongoDB driver | Decided by sandbox_transactions::repository_failure::rules::other_work. | repository_failure::a_retirement_stops_at_the_first_unread_row
    pub async fn has_other_authority(
        &self,
        workspace: &Workspace,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let places = other_authorities(workspace.sandbox_id.as_str(), workspace.id.as_str());
        let mut found = Vec::with_capacity(places.len());
        loop {
            let (collection, filter) = match other_work(&found, places.len()) {
                OtherWork::Read(next) => &places[next],
                OtherWork::Held => return Ok(true),
                OtherWork::Free => return Ok(false),
            };
            let row = self
                .retired_child_rows(collection)
                .find_one(filter.clone())
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            found.push(row.is_some());
        }
    }

    /// Some(None) means the failed Workspace has no Agent reservation yet.
    #[doc(hidden)]
    // formal: blocked — Read the only Agent and Worktree of the Sandbox, then fence both rows. | MongoDB driver and Layer 2 Agent aggregate | Decided by sandbox_transactions::repository_failure::rules::hierarchy_is_unreserved, sandbox_transactions::repository_failure::rules::start_is_unused, sandbox_transactions::repository_failure::rules::hierarchy_is_alone, sandbox_transactions::repository_failure::rules::worktree_is_empty and sandbox_transactions::repository_failure::rules::row_is_held. | repository_failure::a_retirement_stops_at_the_first_unread_row
    pub async fn fence_starting_hierarchy(
        &self,
        workspace: &Workspace,
        operation: TaskOperation<'_>,
        read_agent: Decoder<Agent>,
        session: &mut ClientSession,
    ) -> Result<Option<Option<String>>, ApplyError> {
        let sandbox = workspace.sandbox_id.as_str();
        let (agents, worktrees) = (self.agents(), self.worktree_rows());
        let Some(agent_row) = find(&agents, doc! {"sandbox_id": sandbox}, session).await? else {
            let worktree = match operation.agent_id {
                Some(_) => None,
                None => {
                    let left = find(&worktrees, doc! {"sandbox_id": sandbox}, session).await?;
                    Some(left.is_some())
                }
            };
            let free = hierarchy_is_unreserved(operation.agent_id.is_some(), worktree);
            return Ok(free.then_some(None));
        };
        let agent = read_agent(&agent_row).map_err(ApplyError::Domain)?;
        let Some(stored_lease @ Bson::Document(_)) = agent_row.get("op_lease") else {
            return Ok(None);
        };
        let lease: ActiveOpLease =
            mongodb::bson::deserialize_from_bson(stored_lease.clone()).map_err(super::corrupt)?;
        if !start_is_unused(lease.op_kind, lease.phase, || {
            is_never_dispatched(&agent, workspace, operation)
        }) {
            return Ok(None);
        }
        let other_agent = has_sibling(&agents, sandbox, agent.id.as_str(), session).await?;
        let other_worktree = if other_agent {
            None
        } else {
            Some(has_sibling(&worktrees, sandbox, agent.worktree_id.as_str(), session).await?)
        };
        if !hierarchy_is_alone(other_agent, other_worktree) {
            return Ok(None);
        }
        let named = doc! {"_id": agent.worktree_id.as_str()};
        let Some(row) = find(&worktrees, named, session).await? else {
            return Ok(None);
        };
        let worktree = read_worktree(&row).map_err(ApplyError::Domain)?;
        if !worktree_is_empty(child_worktree(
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
                &agents,
                agent.id.as_str(),
                agent.revision,
                doc! { "op_lease": stored_lease.clone() },
            ),
            (
                &worktrees,
                worktree.id.as_str(),
                worktree.revision,
                Document::new(),
            ),
        ] {
            let changed = collection
                .update_one(
                    child_fence_filter(id, revision, custody)?,
                    doc! {"$inc": {"repository_cleanup_fence": 1_i64}},
                )
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if !row_is_held(changed.matched_count) {
                return Err(conflict());
            }
        }
        Ok(Some(Some(agent.id.to_string())))
    }

    /// Confirm a seal whose commit was uncertain. The answer is the stored one,
    /// with the Sandbox that it belongs to.
    // formal: blocked — Read the row that the answer describes, check its review, then compare both seals. | MongoDB driver and Layer 2 retirement receipts | Decided by sandbox_transactions::repository_failure::rules::review_is_confirmed. | repository_failure::a_seal_is_confirmed_by_its_own_row
    pub async fn confirm_retirement_seal<S>(
        &self,
        store: &S,
        outcome: RetirementOutcome,
        reviewed: Option<&ReviewedRetirementReceipt>,
        calls: &SealReadbackCalls<S>,
    ) -> Result<Option<(RetirementOutcome, Sandbox)>, SandboxStoreError> {
        let filter = seal_filter(&outcome, reviewed)?;
        let Some(row) = (calls.read)(store, filter).await? else {
            return Ok(None);
        };
        let stored = || (calls.read_review)(&row);
        if !review_is_confirmed(reviewed, stored, |stored, expected| stored == expected)? {
            return Ok(None);
        }
        qualify_retirement_seal(&row, outcome, calls.read_seal).map(Some)
    }
}

/// Every collection that may hold work for a Sandbox, with its filter, in the
/// order of the reads.
// formal: blocked — Name the seven places that can hold other work of the Sandbox. | BSON | No choice here. The filter holds the comparison. | repository_failure::a_retirement_stops_at_the_first_unread_row
pub fn other_authorities(sandbox: &str, workspace: &str) -> [(&'static str, Document); 7] {
    [
        (
            "workspaces",
            doc! {"sandbox_id": sandbox, "_id": {"$ne": workspace}},
        ),
        // A binding names its Sandbox inside the record. An older row may name
        // it beside the record. Either name keeps the Sandbox.
        (
            "provider_bindings",
            doc! {"$or": [{"record.sandbox_id": sandbox}, {"sandbox_id": sandbox}]},
        ),
        ("resource_shares", doc! {"sandbox_id": sandbox}),
        ("sandbox_sessions", doc! {"sandbox_id": sandbox}),
        ("agent_reuse_bindings", doc! {"sandbox_id": sandbox}),
        ("warm_sandboxes", doc! {"_id": sandbox}),
        ("native_prepared_sandboxes", doc! {"_id": sandbox}),
    ]
}

/// The row of a child as it was read, before any reuse cleanup.
// formal: blocked — Encode the revision that was read. | BSON | No choice here. A revision without a stored form is corrupt. | repository_failure::a_child_is_fenced_at_its_own_revision
pub fn child_fence_filter(
    id: &str,
    revision: u64,
    custody: Document,
) -> Result<Document, ApplyError> {
    let revision = signed(revision, "repository cleanup child revision").map_err(super::corrupt)?;
    let mut filter = doc! {
        "_id": id,
        "revision": revision,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
    };
    filter.extend(custody);
    Ok(filter)
}

/// Whether the Sandbox still belongs to the failed Workspace alone.
// formal: blocked — Borrow the named fields of the Sandbox, the Workspace and the runtime. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::repository_failure::rules::allocation_is_unchanged. | repository_failure::a_changed_sandbox_is_kept
pub fn is_same_allocation(
    sandbox: &Sandbox,
    workspace: &Workspace,
    runtime: &RepositoryPreparationRuntime,
) -> bool {
    let stored = StoredAllocation {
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
    };
    let failed = FailedRuntime {
        binding: &runtime.binding,
        bound_generation: runtime.binding.provision_generation,
        generation: runtime.generation,
        key_generation: runtime.key_generation,
    };
    allocation_is_unchanged(
        stored,
        failed,
        |stored, failed| stored == failed,
        || workspace.origin_matches_sandbox_profile(sandbox),
    )
}

/// The source of a Workspace. Only a snapshot can end with its Sandbox.
#[doc(hidden)]
// formal: blocked — Name each of the four stored sources as the one of the same meaning. | Layer 2 Workspace source without a verified export | No choice here. A plain repository and an empty Workspace are no snapshot. | repository_failure::every_stored_source_keeps_its_meaning
pub fn prepared_source(source: &WorkspaceSource) -> PreparedSource<'_> {
    match source {
        WorkspaceSource::PublicRepositorySnapshot { url, commit, .. } => {
            PreparedSource::Public(PublicSource { url, commit })
        }
        WorkspaceSource::RepositorySnapshot { url, reference, .. } => {
            PreparedSource::Repository(url, reference.as_deref())
        }
        WorkspaceSource::GitRepository { .. } | WorkspaceSource::Empty => PreparedSource::Other,
    }
}

/// How far a first message has come.
#[doc(hidden)]
// formal: blocked — Name each of the seven stored states as the state of the same name. | Layer 2 first message without a verified export | No choice here. | repository_failure::every_stored_delivery_keeps_its_meaning
pub fn message_state(state: FirstMessageDelivery) -> first_message_shape::FirstMessageDelivery {
    use first_message_shape::FirstMessageDelivery as State;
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

/// What a first message is for.
#[doc(hidden)]
// formal: blocked — Name both stored purposes and keep an absent one. | Layer 2 first message without a verified export | No choice here. | repository_failure::every_stored_purpose_keeps_its_meaning
pub fn message_purpose(purpose: Option<FirstMessagePurpose>) -> Option<MessagePurpose> {
    purpose.map(|purpose| match purpose {
        FirstMessagePurpose::Setup => MessagePurpose::Setup,
        FirstMessagePurpose::Task => MessagePurpose::Task,
    })
}

/// Whether this operation created the failed Workspace for its own repository.
// formal: blocked — Borrow the request, both pins and the source of the Workspace. | Layer 2 Workspace aggregate | Decided by sandbox_transactions::repository_failure::rules::task_prepared_source. | repository_failure::a_task_owns_the_source_it_asked_for
pub fn is_original_task(operation: TaskOperation<'_>, workspace: &Workspace) -> bool {
    let task = RepositoryTask {
        behavior: operation.behavior,
        owner: operation.owner,
        names_sandbox: operation.names_sandbox,
        names_workspace: operation.names_workspace,
        repository: operation.repository.map(|(url, _)| url),
        reference: operation.repository.and_then(|(_, reference)| reference),
        has_message: operation.message.is_some(),
        public: operation.public.map(|pin| PublicSource {
            url: &pin.url,
            commit: &pin.commit,
        }),
        connected: operation.connected.map(|pin| ConnectedSource {
            owner: &pin.owner,
            repository: &pin.repository,
            connected: &pin.connection.repository,
            commit: &pin.commit,
        }),
        commit: operation.commit,
    };
    task_prepared_source(
        task,
        prepared_source(&workspace.source),
        |url, connected| url == format!("https://github.com/{connected}"),
    )
}

/// Whether the Agent of this operation is still starting and nothing ran for it.
// formal: blocked — Borrow the named fields of the Agent and its first message. | Layer 2 Agent aggregate | Decided by sandbox_transactions::repository_failure::rules::starting_agent_is_unsent. | repository_failure::only_an_untouched_first_agent_is_ended
pub fn is_never_dispatched(
    agent: &Agent,
    workspace: &Workspace,
    operation: TaskOperation<'_>,
) -> bool {
    let starting = StartingAgent {
        owner: agent.owner.as_str(),
        workspace_owner: workspace.owner.as_str(),
        sandbox_id: agent.sandbox_id.as_str(),
        workspace_sandbox: workspace.sandbox_id.as_str(),
        workspace_id: agent.workspace_id.as_str(),
        failed_workspace: workspace.id.as_str(),
        origin_operation: agent_operation(agent),
        operation_id: operation.id,
        agent_id: agent.id.as_str(),
        recorded_agent: operation.agent_id,
        status: agent.status,
        stop_requested: agent.requested_stop_reason.is_some(),
        has_no_effects: agent.has_no_runtime_effects(),
    };
    let first = agent
        .conversation
        .first_message
        .as_ref()
        .map(|first| QueuedMessage {
            state: message_state(first.state),
            purpose: message_purpose(first.purpose),
            text: &first.text,
            attempt: first.attempt,
            dispatch_generation: first.dispatch_generation,
            was_fenced: first.dispatch_fenced_at.is_some(),
        });
    starting_agent_is_unsent(
        starting,
        first,
        operation.message,
        operation.setup_message,
        operation.public.is_some(),
    )
}

/// The operation that created this Agent.
#[doc(hidden)]
// formal: blocked — Borrow the operation of a lifecycle origin. | Layer 2 AgentOrigin | Decided by sandbox_transactions::repository_failure::rules::starting_agent_is_own. | stored_kinds::only_a_lifecycle_origin_names_an_operation
pub fn agent_operation(agent: &Agent) -> Option<&str> {
    match &agent.origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id),
        _ => None,
    }
}

/// The operation that created this Sandbox.
#[doc(hidden)]
// formal: blocked — Borrow the operation of a lifecycle origin. | Layer 2 SandboxOrigin | Decided by sandbox_transactions::repository_failure::rules::bootstrap_parent_is_idle. | stored_kinds::only_a_lifecycle_origin_names_an_operation
pub fn sandbox_operation(sandbox: &Sandbox) -> Option<&str> {
    match &sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id),
        _ => None,
    }
}

// formal: no decision — Borrow the names of a Worktree beside those of its Agent and its parent.
fn child_worktree<'a>(
    worktree: &'a Worktree,
    agent: &'a Agent,
    (parent_owner, parent_id, parent_workspace): (&'a str, &'a str, &'a str),
) -> ChildWorktree<'a> {
    ChildWorktree {
        owner: worktree.owner.as_str(),
        parent_owner,
        sandbox_id: worktree.sandbox_id.as_str(),
        parent_id,
        workspace_id: worktree.workspace_id.as_str(),
        parent_workspace,
        agent: worktree.agent_id.as_ref().map(|agent| agent.as_str()),
        agent_id: agent.id.as_str(),
        status: worktree.status,
        base_commit: &worktree.base_commit,
    }
}

// formal: blocked — Read one row in the transaction. | MongoDB driver | No choice here. | repository_failure::a_retirement_stops_at_the_first_unread_row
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

/// Whether the Sandbox has another row in this collection.
// formal: blocked — Read one row beside the named one. | MongoDB driver | No choice here. | repository_failure::a_retirement_stops_at_the_first_unread_row
async fn has_sibling(
    collection: &Collection<Document>,
    sandbox: &str,
    id: &str,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let filter = doc! {"sandbox_id": sandbox, "_id": {"$ne": id}};
    Ok(find(collection, filter, session).await?.is_some())
}

/// The answer of a retirement without its receipt.
#[doc(hidden)]
// formal: blocked — Name each of the three outcomes and borrow the purge time of a retired one. | Domain retirement receipt without a verified export | No choice here. | repository_failure::only_an_actual_new_seal_ends_the_task
pub fn seal_answer(outcome: &RetirementOutcome) -> SealAnswer<'_> {
    match outcome {
        RetirementOutcome::Sealed(_) => SealAnswer::Sealed,
        RetirementOutcome::Replayed(_) => SealAnswer::Replayed,
        RetirementOutcome::Retired { purge_after, .. } => SealAnswer::Retired(purge_after),
    }
}

/// Whether the operation may fail after this answer.
#[doc(hidden)]
// formal: blocked — Ask the rule about the outcome of the seal. | Domain retirement receipt without a verified export | Decided by sandbox_transactions::repository_failure::rules::seal_is_new. | repository_failure::only_an_actual_new_seal_ends_the_task
pub fn is_new_seal(outcome: &RetirementOutcome) -> bool {
    seal_is_new(seal_answer(outcome))
}

/// The one row that confirms this answer.
// formal: blocked — Encode the receipt and the review that the row must hold. | BSON and Layer 2 retirement receipts | Decided by sandbox_transactions::repository_failure::rules::confirming_purge. | repository_failure::a_seal_is_confirmed_by_its_own_row
pub fn seal_filter(
    outcome: &RetirementOutcome,
    reviewed: Option<&ReviewedRetirementReceipt>,
) -> Result<Document, SandboxStoreError> {
    let mut filter = match confirming_purge(seal_answer(outcome)) {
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
            REVIEW,
            record_bson(reviewed).map_err(SandboxStoreError::Corrupt)?,
        );
    }
    Ok(filter)
}

/// Workspace reconciliation calls this on the parent in its own snapshot.
// formal: blocked — Read the seal of the row and build the answer that it confirms. | BSON and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::repository_failure::rules::seal_readback. | repository_failure::a_seal_is_read_back_with_its_receipt
pub fn qualify_retirement_seal(
    row: &Document,
    outcome: RetirementOutcome,
    read_seal: Decoder<(Sandbox, RetirementReceipt)>,
) -> Result<(RetirementOutcome, Sandbox), SandboxStoreError> {
    let (sandbox, receipt) = read_seal(row)?;
    let readback = seal_readback(
        sandbox.status,
        row.get_str("purge_after").ok(),
        seal_answer(&outcome),
        (&receipt, outcome.receipt()),
        |stored, answered| stored == answered,
    );
    let confirmed = match readback {
        SealReadback::Retired(purge_after) => RetirementOutcome::Retired {
            purge_after: purge_after.into(),
            receipt,
        },
        SealReadback::Unchanged => outcome,
        SealReadback::Corrupt => {
            return Err(SandboxStoreError::Corrupt(
                "retirement readback disagrees with its receipt".into(),
            ))
        }
    };
    Ok((confirmed, sandbox))
}

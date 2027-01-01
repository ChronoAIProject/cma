//! End the unclaimed Agent of a failed lifecycle Create.
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::{
    profiles::content_digest,
    sandbox::{
        store::SandboxStoreError, Agent, AgentOrigin, Sandbox, SandboxOrigin, TypedFailure,
        Workspace, Worktree, WorktreeStatus,
    },
};
use mongodb::bson::{doc, Bson, Document};

use super::{
    application::{StartingLog, StartupEnd},
    claim::StartupCommandWitness,
    projection::{
        classification::{invalid, ApplyError},
        FailedProjection,
    },
};
use crate::{
    agent_control_lineage::no_open_record,
    agent_failure_pacing::ownership::SETTLED_OPERATION,
    agent_log_segments::{
        log_store::{core_store, AgentLogs},
        publication,
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
    },
    agent_log_storage::publication_admission::PublicationIdentity,
    guarded::{lifecycle_admission_filter, transition_with_fence_where},
    sandbox_transactions::{
        operation_phase_rules::confirmed_transition, ApplyError as CreateError,
    },
    worktrees::read_worktree,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    bootstrap_step, command_fits, ends_with_parent, AgentRow, BootstrapStep, Created, EmptyTree,
    FailedParent, Place, WaitingAgent,
};

/// Fields that name a receiver or a runtime of the Agent.
const ATTACHMENTS: [&str; 2] = ["startup_receiver_epoch", "runtime_attachment"];

/// The Agent of a failed Create, as this transaction read it.
struct Bootstrap<'a> {
    parent: &'a Sandbox,
    workspace: &'a Workspace,
    row: &'a Document,
    current: &'a Agent,
    at: &'a str,
}

// formal: no decision — Name the parents of an Agent.
fn agent_place(agent: &Agent) -> Place<'_> {
    Place {
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
    }
}

// formal: core — Fail an unclaimed Agent with its first message and its empty Worktree. | Layer 2 Agent, Worktree and first message | Each row gets its own end only after the whole reservation was compared with the failed parent. | agent_log_segments::startup_failure::parent::rules::ends_with_parent
pub fn bootstrap_failure(
    parent: &Sandbox,
    workspace: &Workspace,
    agent: &Agent,
    tree: &Worktree,
    at: &str,
) -> Result<FailedProjection, SandboxStoreError> {
    let created = FailedParent {
        created: Created {
            place: Place {
                owner: parent.owner.as_str(),
                sandbox: parent.id.as_str(),
                workspace: workspace.id.as_str(),
            },
            operation: match &parent.origin {
                SandboxOrigin::Lifecycle { operation_id } => Some(operation_id),
                _ => None,
            },
        },
        status: parent.status,
    };
    let waiting = WaitingAgent {
        id: agent.id.as_str(),
        worktree: agent.worktree_id.as_str(),
        created: Created {
            place: agent_place(agent),
            operation: match &agent.origin {
                AgentOrigin::Lifecycle { operation_id } => Some(operation_id),
                _ => None,
            },
        },
        status: agent.status,
        stop_requested: agent.requested_stop_reason.is_some(),
        work_leased: agent.work.lease.is_some(),
        runtime_unused: agent.has_no_runtime_effects(),
    };
    let empty = EmptyTree {
        id: tree.id.as_str(),
        agent: tree.agent_id.as_ref().map(|holder| holder.as_str()),
        place: Place {
            owner: tree.owner.as_str(),
            sandbox: tree.sandbox_id.as_str(),
            workspace: tree.workspace_id.as_str(),
        },
        status: tree.status,
        empty: tree.base_commit.is_empty(),
    };
    let lease = agent.operation_lease().map(|lease| lease.observe());
    if !ends_with_parent(created, waiting, lease.as_ref(), empty) {
        return Err(SandboxStoreError::Conflict);
    }
    let mut tree = tree.clone();
    tree.transition(WorktreeStatus::Failed)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let failure = TypedFailure {
        class: "agent_parent_failed".into(),
        detail: "The Sandbox could not start".into(),
    };
    let mut next = agent.clone();
    if let Some(first) = &mut next.conversation.first_message {
        first
            .fail_startup(at.into())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    }
    FailedProjection::from_reason(next, tree, failure, at).map_err(ApplyError::into_store)
}

/// End the Agent that a lifecycle Create reserved, on the transaction that fails its Sandbox.
// formal: core — End the Agent of a failed Create, or accept its earlier end. | MongoDB driver, key library and Layer 2 Agent | The Agent is found by the unique admission key of the operation, also when its Workspace row is absent. | agent_log_segments::startup_failure::parent::rules::bootstrap_step
pub async fn fail_bootstrap<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    end: &StartupEnd<A>,
    scope: &mut TransactionScope<'_>,
    parent: &Sandbox,
    workspace: Option<&Workspace>,
    operation_id: &str,
    at: &str,
) -> Result<(), CreateError> {
    let conflict = || CreateError::Domain(SandboxStoreError::Conflict);
    let origin = AgentOrigin::Lifecycle {
        operation_id: operation_id.to_owned(),
    };
    let digest = content_digest(&origin).map_err(|_| conflict())?;
    let filter = doc! {
        "owner": parent.owner.as_str(), "creation_key": format!("lifecycle:{digest}"),
    };
    let found = scope.find_one(store.agents, filter).await;
    let Some(row) = found.map_err(CreateError::Driver)? else {
        return Ok(());
    };
    let workspace = workspace.ok_or_else(conflict)?;
    let current = P::read_agent(&row).map_err(CreateError::Domain)?;
    let own = Created {
        place: Place {
            owner: parent.owner.as_str(),
            sandbox: parent.id.as_str(),
            workspace: workspace.id.as_str(),
        },
        operation: Some(operation_id),
    };
    let created = Created {
        place: agent_place(&current),
        operation: match &current.origin {
            AgentOrigin::Lifecycle { operation_id } => Some(operation_id),
            _ => None,
        },
    };
    let first = current.conversation.first_message.as_ref();
    let agent_row = AgentRow {
        status: current.status,
        never_opened: no_open_record(&row, &current),
        attached: ATTACHMENTS
            .iter()
            .any(|key| row.get(*key).is_some_and(|value| *value != Bson::Null)),
        stop_requested: current.requested_stop_reason.is_some(),
        work_leased: current.work.lease.is_some(),
        operating: current.operation_lease().is_some(),
        message_open: first.is_some_and(|first| !first.is_terminal()),
    };
    match bootstrap_step(own, created, agent_row) {
        BootstrapStep::Refuse => return Err(conflict()),
        BootstrapStep::Settled => return Ok(()),
        BootstrapStep::Fail => {}
    }
    let bootstrap = Bootstrap {
        parent,
        workspace,
        row: &row,
        current: &current,
        at,
    };
    let ended = bootstrap.fail(store, end, scope).await;
    ended.map_err(|error| match error {
        ApplyError::Driver(error) => CreateError::Driver(error),
        error => CreateError::Domain(error.into_store()),
    })
}

impl Bootstrap<'_> {
    // formal: core — Fail the Agent only with the Worktree and the durable command of its startup. | BSON and MongoDB driver | Both are read before the first write, and a leased Worktree is not found. | agent_log_segments::startup_failure::parent::rules::command_fits
    async fn fail<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        end: &StartupEnd<A>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(), ApplyError> {
        let current = self.current;
        let filter = doc! {"_id": current.worktree_id.as_str(), "op_lease": {"$exists": false}};
        let trees = core_store(store).worktree_rows();
        let tree = scope.find_one(&trees, filter).await?;
        let tree = tree.as_ref().map(read_worktree).transpose()?;
        let tree = tree.ok_or(SandboxStoreError::Conflict)?;
        let failed = bootstrap_failure(self.parent, self.workspace, current, &tree, self.at)?;
        let command =
            (end.read_command)(store.application, self.row, current, scope.session()).await?;
        if !command_fits(
            command.receipt.is_some(),
            command.pending,
            current.conversation.first_message.is_some(),
        ) {
            return Err(SandboxStoreError::Conflict.into());
        }
        self.publish(store, end, scope, &tree, &failed, &command)
            .await
    }

    // formal: core — Write the end of the Agent, its Worktree, its event and its command, then settle the operation. | BSON, key library and MongoDB driver | Every write names the revision and the lease that were read; the last one must apply. | sandbox_transactions::operation_phase_rules::confirmed_transition
    async fn publish<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        end: &StartupEnd<A>,
        scope: &mut TransactionScope<'_>,
        tree: &Worktree,
        failed: &FailedProjection,
        command: &StartupCommandWitness,
    ) -> Result<(), ApplyError> {
        let current = self.current;
        let id = current.id.as_str();
        let lease = current
            .operation_lease()
            .ok_or(SandboxStoreError::Conflict)?;
        let stored_lease = self.row.get_document("op_lease").map_err(invalid)?;
        let predicate = doc! {
            "revision": signed(current.revision, "Agent revision").map_err(invalid)?,
            "op_lease": stored_lease,
            "startup_open_payload": {"$exists": false},
            "startup_open_provenance": {"$exists": false},
        };
        let filter = lifecycle_admission_filter(id, Some(lease.op_fence), "starting", predicate)?;
        let key = lease
            .effect_keys(id)
            .supervisor_operation_key("fail_parent_create");
        let operation = PublicationIdentity {
            key: key.to_string(),
            fingerprint: publication::request_digest(&(
                self.parent.revision,
                lease,
                &command.receipt,
                &failed.agent,
            ))?,
            appended_at: self.at.into(),
        };
        let log = StartingLog {
            store,
            complete: end.complete_log,
        };
        failed
            .publish_guarded(&log, scope, self.row, current, operation, filter)
            .await?;
        failed.publish_worktree(store, scope, tree).await?;
        failed
            .append_event(store.application, end.append_event, scope)
            .await?;
        if let Some(receipt) = command.receipt.as_ref() {
            let hold = command.hold.as_deref();
            let (fence, failure) = (lease.op_fence, &failed.command_failure);
            (end.fail_command)(
                store.application,
                scope.session(),
                fence,
                receipt,
                hold,
                failure,
            )
            .await
            .map_err(ApplyError::command)?;
        }
        let revision = signed(failed.agent.revision, "Agent revision").map_err(invalid)?;
        let own = doc! {"revision": revision, "op_lease": stored_lease};
        let settled = doc! {"$set": {(SETTLED_OPERATION): {
            "operation_id": &lease.op_id,
            "op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "observation_generation": revision,
        }}};
        let (agents, session) = (store.agents, scope.session());
        let fence = lease.op_fence;
        let ended = transition_with_fence_where(agents, session, id, fence, "failed", own, settled);
        if confirmed_transition(ended.await?) != Confirmed::Applied(()) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }
}

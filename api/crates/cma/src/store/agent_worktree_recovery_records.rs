//! Recovery snapshots, quota/cleanup fences and exact ambiguous-commit evidence.
use super::{
    agent_log_integrity::{carry_integrity_for_revision, AppendCapacity, TransactionLogError},
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        read_format,
        transaction_scope::TransactionScope,
        writer_commit::{self, AggregateUpdate, PublicationInput},
    },
    agents::{agent_replacement_fields, read_agent},
    sandbox_mongo::{record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION},
    sandboxes::read_sandbox,
    workspaces::{read_workspace, workspace_replacement_fields},
    worktrees::{read_worktree, worktree_document, worktree_replacement_fields},
};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::{
    store::{AgentControlStoreError as Domain, SandboxStoreError},
    Agent, AgentWorktreeRecoveryMutation, Sandbox, Workspace, Worktree,
};
use layer2_core::{AgentId, Caller, Capability};
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
};

pub(super) enum ApplyError {
    Domain(Domain),
    Driver(mongodb::error::Error),
}
impl From<Domain> for ApplyError {
    fn from(error: Domain) -> Self {
        Self::Domain(error)
    }
}
impl From<mongodb::error::Error> for ApplyError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}
impl From<SandboxStoreError> for ApplyError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(match error {
            SandboxStoreError::NotFound => Domain::NotFound,
            SandboxStoreError::CreditRestricted => Domain::CreditRestricted,
            SandboxStoreError::Conflict => Domain::Conflict,
            SandboxStoreError::Corrupt(detail) => Domain::Corrupt(detail),
            other => Domain::Unavailable(other.to_string()),
        })
    }
}
impl From<TransactionLogError> for ApplyError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => error.into(),
            TransactionLogError::Driver(error) => error.into(),
        }
    }
}

pub(super) struct Snapshot {
    row: Document,
    pub(super) agent: Agent,
    pub(super) worktree: Worktree,
    pub(super) workspace: Workspace,
    pub(super) sandbox: Sandbox,
}

pub(super) async fn load(
    store: &MongoSandboxStore,
    id: &AgentId,
    caller: &Caller,
    scope: &mut TransactionScope<'_>,
) -> Result<Snapshot, ApplyError> {
    let document = scope
        .find_one(&store.agents, doc! {"_id":id.as_str()})
        .await?
        .ok_or(Domain::NotFound)?;
    let agent = read_agent(&document)?;
    if !caller.authorization.allows(Capability::ControlAnySandbox)
        && (caller.subject != agent.owner
            || !caller.authorization.allows(Capability::UseOwnSandboxes))
    {
        return Err(Domain::NotFound.into());
    }
    let worktree = scope
        .find_one(&store.worktrees, doc! {"_id":agent.worktree_id.as_str()})
        .await?
        .ok_or(Domain::WorktreeRecoveryConflict)?;
    let workspace = scope
        .find_one(&store.workspaces, doc! {"_id":agent.workspace_id.as_str()})
        .await?
        .ok_or(Domain::WorktreeRecoveryConflict)?;
    let sandbox = scope
        .find_one(&store.sandboxes, doc! {"_id":agent.sandbox_id.as_str()})
        .await?
        .ok_or(Domain::WorktreeRecoveryConflict)?;
    Ok(Snapshot {
        row: document,
        agent,
        worktree: read_worktree(&worktree)?,
        workspace: read_workspace(&workspace)?,
        sandbox: read_sandbox(&sandbox)?,
    })
}
fn filter(id: &str, revision: u64) -> Result<Document, ApplyError> {
    Ok(
        doc! {"_id":id,"document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "revision": signed(revision,"worktree recovery revision").map_err(Domain::Corrupt)?,
        "channel_reuse_cleanup_execution":{"$exists":false}},
    )
}
pub(super) async fn fence_parents(
    store: &MongoSandboxStore,
    current: &Snapshot,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let mut parent = filter(current.sandbox.id.as_str(), current.sandbox.revision)?;
    parent.insert(
        "owned_workspace_cleanup_admission_v1",
        doc! {"$exists":false},
    );
    let result = scope
        .update_one(
            &store.sandboxes,
            crate::store::work_schema::query(parent),
            doc! {"$inc":{"workspace_admission_fence":1_i64}},
        )
        .await?;
    if result.matched_count != 1 {
        return Err(Domain::Conflict.into());
    }
    let mut parent = filter(current.workspace.id.as_str(), current.workspace.revision)?;
    parent.insert(
        "owned_workspace_cleanup_admission_v1",
        doc! {"$exists":false},
    );
    let result = scope
        .update_one(
            &store.workspaces,
            crate::store::work_schema::query(parent),
            doc! {"$inc":{"removal_lock_fence":1_i64}},
        )
        .await?;
    if result.matched_count != 1 {
        return Err(Domain::Conflict.into());
    }
    Ok(())
}
pub(super) async fn replace(
    store: &MongoSandboxStore,
    current: &Snapshot,
    next: &AgentWorktreeRecoveryMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let mut agent = filter(current.agent.id.as_str(), current.agent.revision)?;
    agent.remove("document_schema_version");
    let last_seq = signed(current.agent.conversation.last_seq, "agent log sequence")
        .map_err(Domain::Corrupt)?;
    agent.insert("last_seq", last_seq);
    agent.insert("record.conversation.last_seq", last_seq);
    agent.insert("channel_history_seal", doc! {"$exists":false});
    let current_row = &current.row;
    let predecessor_fence = current.agent.operation_fence();
    if let Some(lease) = current_row.get("op_lease") {
        agent.insert("op_lease", lease);
    }
    let mut agent = lifecycle_admission_filter(
        current.agent.id.as_str(),
        (predecessor_fence > 0).then_some(predecessor_fence),
        "failed",
        agent,
    )
    .map_err(|error| Domain::Corrupt(error.to_string()))?;
    let successor = next.agent.operation_lease().ok_or(Domain::Conflict)?;
    let mut agent_fields = agent_replacement_fields(&next.agent)?;
    agent_fields.insert("op_lease", record_bson(successor).map_err(Domain::Corrupt)?);
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        current_row,
        &current.agent,
        &next.agent,
        &mut agent_fields,
    )?;
    if read_format(current_row)?.is_some() {
        let operation = PublicationIdentity {
            key: successor
                .effect_keys(next.agent.id.as_str())
                .supervisor_operation_key("admit_agent_worktree_recovery")
                .to_string(),
            fingerprint: publication::request_digest(&(successor, &next.successor_worktree))?,
            appended_at: next.agent.updated_at.clone(),
        };
        writer_commit::publish_existing(
            store,
            scope,
            PublicationInput {
                operation: &operation,
                current: &current.agent,
                next: &next.agent,
                logs: &[],
                capacity: AppendCapacity::Normal,
                result_digest: publication::result_digest(&(&next.agent, successor))?,
            },
            AggregateUpdate {
                filter: agent,
                fields: agent_fields,
            },
        )
        .await?;
    } else {
        agent.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        carry_integrity_for_revision(current_row, &current.agent, &next.agent, &mut agent_fields)?;
        let result = scope
            .update_one(&store.agents, agent, doc! {"$set":agent_fields})
            .await?;
        if result.matched_count != 1 {
            return Err(Domain::Conflict.into());
        }
    }
    let mut worktree = filter(current.worktree.id.as_str(), current.worktree.revision)?;
    worktree.insert("record.agent_id", current.agent.id.as_str());
    let result = scope
        .update_one(
            &store.worktrees,
            worktree,
            doc! {"$set":worktree_replacement_fields(&next.retained_worktree)?},
        )
        .await?;
    if result.matched_count != 1 {
        return Err(Domain::Conflict.into());
    }
    let mut workspace = filter(current.workspace.id.as_str(), current.workspace.revision)?;
    workspace.insert(
        "owned_workspace_cleanup_admission_v1",
        doc! {"$exists":false},
    );
    workspace.insert(
        "next_worktree_number",
        signed(current.workspace.next_worktree_number, "worktree number")
            .map_err(Domain::Corrupt)?,
    );
    let result = scope
        .update_one(
            &store.workspaces,
            crate::store::work_schema::query(workspace),
            crate::store::work_lease_update::replacement(workspace_replacement_fields(
                &next.workspace,
            )?),
        )
        .await?;
    if result.matched_count != 1 {
        return Err(Domain::Conflict.into());
    }
    scope
        .insert_one(
            &store.worktrees,
            worktree_document(&next.successor_worktree)?,
        )
        .await?;
    Ok(())
}
pub(super) async fn reconcile(
    store: &MongoSandboxStore,
    expected: &AgentWorktreeRecoveryMutation,
    timestamp: Timestamp,
) -> Result<Agent, Domain> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(timestamp)
        .await
        .map_err(|error| Domain::Unavailable(error.to_string()))?;
    let result: Result<Agent, ApplyError> = async {
        let document = store
            .agents
            .find_one(doc! {"_id":expected.agent.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let current = read_agent(&document)?;
        let retained = store
            .worktrees
            .find_one(doc! {"_id":expected.retained_worktree.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let successor = store
            .worktrees
            .find_one(doc! {"_id":expected.successor_worktree.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let workspace = store
            .workspaces
            .find_one(doc! {"_id":expected.workspace.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let workspace = read_workspace(&workspace)?;
        let sandbox = store
            .sandboxes
            .find_one(doc! {"_id":expected.agent.sandbox_id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let sandbox = read_sandbox(&sandbox)?;
        if workspace.id != expected.workspace.id
            || workspace.owner != expected.workspace.owner
            || workspace.sandbox_id != expected.workspace.sandbox_id
            || workspace.revision < expected.workspace.revision
            || workspace.next_worktree_number < expected.workspace.next_worktree_number
            || sandbox.id != expected.agent.sandbox_id
            || sandbox.owner != expected.agent.owner
        {
            return Err(Domain::WorktreeRecoveryConflict.into());
        }
        if !super::agent_control_transaction::same_agent_incarnation(&current, &expected.agent)
            || current.revision < expected.agent.revision
            || (current.revision == expected.agent.revision
                && current.operation_lease() != expected.agent.operation_lease())
            || current.work.worktree_recoveries != expected.agent.work.worktree_recoveries
            || read_worktree(&retained)? != expected.retained_worktree
            || read_worktree(&successor)? != expected.successor_worktree
        {
            return Err(Domain::WorktreeRecoveryConflict.into());
        }
        Ok(current)
    }
    .await;
    result.map_err(|error| match error {
        ApplyError::Domain(Domain::Corrupt(detail)) => Domain::Corrupt(detail),
        _ => Domain::Unavailable("agent worktree recovery commit remains unknown".into()),
    })
}

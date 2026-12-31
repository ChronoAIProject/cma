//! Hold the parents of an Agent while the result of its pending skill is published.
use crate::{
    agent_access_requests::worker_rules::exactly_one_match, agent_admission_errors::ApplyError,
    agent_log_segments::transaction_scope::TransactionScope, sandbox_storage::signed,
    work_schema::envelope, workspaces::read_workspace, worktrees::read_worktree, CoreStore,
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{
    store::{
        requires_agent_skill_result_guard, AgentSkillResultGuard, AgentWorkMutation,
        SandboxStoreError,
    },
    Agent, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

pub mod rules;
use rules::{needed_guard, stored_parent, SkillResultRefusal};

/// Compare the three parents with the guard, then write to each of them, so that
/// a parent change after this snapshot conflicts with the publication.
// formal: blocked — Read the three parents, have Layer 2 compare them with the guard, and hold each of them. | MongoDB driver and the row reader of the caller | Decided by agent_worker_transaction::skill_result::rules::needed_guard, agent_worker_transaction::skill_result::rules::stored_parent and agent_access_requests::worker_rules::exactly_one_match. | skill_result_fence::every_parent_is_read_compared_and_held
pub async fn fence(
    store: &CoreStore,
    current: &Agent,
    mutation: &AgentWorkMutation,
    guard: Option<&AgentSkillResultGuard>,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let required = requires_agent_skill_result_guard(current, mutation);
    let Some(guard) = needed_guard(required, guard).map_err(refused)? else {
        return Ok(());
    };
    let sandboxes = store.sandboxes();
    let workspaces = store.workspace_rows();
    let worktrees = store.worktree_rows();
    let sandbox = parent(&sandboxes, current.sandbox_id.as_str(), read_sandbox, scope).await?;
    let workspace = parent(
        &workspaces,
        current.workspace_id.as_str(),
        read_workspace,
        scope,
    )
    .await?;
    let worktree = parent(
        &worktrees,
        current.worktree_id.as_str(),
        read_worktree,
        scope,
    )
    .await?;
    guard
        .validate(current, &sandbox, &workspace, &worktree)
        .map_err(ApplyError::Domain)?;
    // These real writes invalidate a snapshot that predates a parent change.
    // They commit or roll back with the Agent and either log-storage format.
    hold(&sandboxes, sandbox.id.as_str(), sandbox.revision, scope).await?;
    hold(
        &workspaces,
        workspace.id.as_str(),
        workspace.revision,
        scope,
    )
    .await?;
    hold(&worktrees, worktree.id.as_str(), worktree.revision, scope).await
}

// formal: blocked — Read one parent in the transaction. | MongoDB driver and the row reader of the caller | Decided by agent_worker_transaction::skill_result::rules::stored_parent. | skill_result_fence::a_missing_or_unreadable_parent_ends_the_publication
async fn parent<T>(
    rows: &Collection<Document>,
    id: &str,
    read: fn(&Document) -> Result<T, SandboxStoreError>,
    scope: &mut TransactionScope<'_>,
) -> Result<T, ApplyError> {
    let row = scope
        .find_one(rows, doc! {"_id": id})
        .await
        .map_err(ApplyError::Driver)?;
    let row = stored_parent(row).map_err(refused)?;
    read(&row).map_err(ApplyError::Domain)
}

// formal: core — Write to one parent at the compared revision, and require that write. | MongoDB driver | The server counts the matched rows. | agent_access_requests::worker_rules::exactly_one_match
async fn hold(
    rows: &Collection<Document>,
    id: &str,
    revision: u64,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let written = scope
        .update_one(
            rows,
            unchanged(rows, id, revision)?,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .await
        .map_err(ApplyError::Driver)?;
    if exactly_one_match(written.matched_count) {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: blocked — Select the parent at the compared revision without a cleanup. | BSON document builder and Kit integer conversion | Both cleanup fields must be absent. A revision above Int64 is a conflict. | skill_result_fence::every_parent_is_read_compared_and_held
pub(super) fn unchanged(
    rows: &Collection<Document>,
    id: &str,
    revision: u64,
) -> Result<Document, ApplyError> {
    let revision = signed(revision, "skill parent revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let filter = doc! {
        "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": revision,
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
        "channel_reuse_cleanup_execution": {"$exists": false},
    };
    Ok(envelope::for_collection(rows, filter))
}

// formal: blocked — Name the store error of a refusal. | Layer 2 store error | A wrong guard is a conflict, a missing parent is not found. | skill_result_fence::each_refusal_has_its_own_error
pub(super) fn refused(refusal: SkillResultRefusal) -> ApplyError {
    ApplyError::Domain(match refusal {
        SkillResultRefusal::GuardMismatch => SandboxStoreError::Conflict,
        SkillResultRefusal::ParentMissing => SandboxStoreError::NotFound,
    })
}

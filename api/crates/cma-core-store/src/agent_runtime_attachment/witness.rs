//! Read the attached runtime of an Agent in one snapshot, between two checks of its owner.
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{OwnershipError, OwnershipToken},
    sandbox::{
        store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError},
        Agent, Sandbox, SandboxStatus, Workspace, WorkspaceStatus, Worktree, WorktreeStatus,
    },
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use std::fmt::Display;
use uuid::Uuid;

use super::{
    decode, invalid, matches_startup, parse_stream,
    rules::{
        agent_attached, conversation_attached, output_attached, owner_current, sandbox_attached,
        stream_kept, tree_proved, workspace_attached, worktree_attached, WorktreeParents,
    },
    RuntimeAttachment, FIELD,
};
use crate::{
    conversation_checkpoint_storage as checkpoint, workspaces::read_workspace,
    worktrees::read_worktree, CoreStore,
};

/// An Agent whose stored parents and runtime were read together.
pub struct RuntimeAttachmentWitness {
    pub agent: Agent,
    pub sandbox: Sandbox,
    pub worktree: Worktree,
    pub attachment: RuntimeAttachment,
    pub choice: RetainedChoice,
}

/// What the Agent row of the same snapshot says about its retained runtime choices.
pub struct RetainedChoice {
    pub application_revision: Option<u64>,
    pub observation: Option<Bson>,
}

/// Whether a token is still current. Without an ownership store there is no answer.
pub type OwnerCheck = Option<Result<(), OwnershipError>>;

/// Ask the ownership of the application about this token.
pub type CheckOwner<S> = for<'a> fn(&'a S, &'a OwnershipToken) -> BoxFuture<'a, OwnerCheck>;

/// The rows of the store, and what the application still owns of this read.
pub struct AttachmentRead<'a, S> {
    pub store: &'a S,
    pub core: &'a CoreStore,
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    /// Whether this operation and fence belong to the running reopen of the Sandbox.
    pub reopens: fn(&Sandbox, &str, u64) -> bool,
    pub check_owner: CheckOwner<S>,
    pub read_choice: fn(&Document, &Agent) -> RetainedChoice,
}

/// A startup claim with the proof of its open.
pub type ProvedStartup<'a> = (&'a AgentStartupClaim, &'a AgentStartupReady);

/// Recheck the live owner on either side of a read-only snapshot. On
/// startup, additionally verify the exact Phase C witness and operation.
// formal: core — Give a witness only when its owner is current before and after the snapshot. | Ownership store of the caller | Read nothing for another owner, and check again only for a found witness. | agent_runtime_attachment::rules::owner_current
pub async fn read_runtime_attachment<S: Sync>(
    source: &AttachmentRead<'_, S>,
    owner: &OwnershipToken,
    startup: Option<ProvedStartup<'_>>,
) -> Result<Option<RuntimeAttachmentWitness>, SandboxStoreError> {
    let check = || (source.check_owner)(source.store, owner);
    if !owner_current(check().await).map_err(unavailable)? {
        return Ok(None);
    }
    let witness = attachment_snapshot(source, owner, startup).await?;
    if witness.is_some() && !owner_current(check().await).map_err(unavailable)? {
        return Ok(None);
    }
    Ok(witness)
}

// formal: core — Accept the attached runtime only with a live Agent, its conversation, its startup and its three parents. | MongoDB driver and Layer 2 rows | Read the Agent, its first command, the Sandbox, the Workspace, the Worktree and the checkpoint in this order in one snapshot, and stop at the first one that does not agree. Also decided by agent_runtime_attachment::rules::conversation_attached, agent_runtime_attachment::rules::sandbox_attached, agent_runtime_attachment::rules::workspace_attached, agent_runtime_attachment::rules::worktree_attached, agent_runtime_attachment::rules::tree_proved. | agent_runtime_attachment::rules::agent_attached
async fn attachment_snapshot<S: Sync>(
    source: &AttachmentRead<'_, S>,
    owner: &OwnershipToken,
    startup: Option<ProvedStartup<'_>>,
) -> Result<Option<RuntimeAttachmentWitness>, SandboxStoreError> {
    let core = source.core;
    let agents = core.agents();
    let mut session = agents
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let own = doc! {"_id": owner.agent_id.as_str()};
    let Some(row) = find(&agents, own, &mut session).await? else {
        return Ok(None);
    };
    let agent = (source.read_agent)(&row)?;
    if !agent_attached(
        agent.status,
        agent.requested_stop_reason.is_some(),
        agent.deleted_at.is_some(),
        agent.id.as_str(),
        owner.agent_id.as_str(),
    ) {
        return Ok(None);
    }
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let mut attachment = decode(value.as_document().ok_or_else(invalid)?)?;
    if !conversation_attached(
        agent.conversation.conversation_id.as_deref(),
        agent.conversation.runtime_generation,
        &attachment.conversation_id,
        attachment.conversation_generation,
    ) {
        return Ok(None);
    }
    if let Some((claim, proof)) = startup {
        if !matches_startup(&row, owner, &agent, &attachment, claim, proof)? {
            return Ok(None);
        }
        if !first_command_released(core, &agent, claim, &mut session).await? {
            return Ok(None);
        }
    }
    let parent = |id: &str| doc! {"_id": id, "owner": agent.owner.as_str()};
    let sandboxes = core.sandboxes();
    let Some(sandbox) = find(&sandboxes, parent(agent.sandbox_id.as_str()), &mut session).await?
    else {
        return Ok(None);
    };
    let sandbox = (source.read_sandbox)(&sandbox)?;
    if !sandbox_attached(
        sandbox.status == SandboxStatus::Active,
        attachment.matches_runtime(&sandbox),
    ) {
        return Ok(None);
    }
    let workspaces = core.workspaces();
    let workspace_id = agent.workspace_id.as_str();
    let Some(workspace) = find(&workspaces, parent(workspace_id), &mut session).await? else {
        return Ok(None);
    };
    let workspace = read_workspace(&workspace)?;
    if !workspace_attached(
        workspace.status == WorkspaceStatus::Ready,
        workspace.sandbox_id.as_str(),
        sandbox.id.as_str(),
    ) {
        return Ok(None);
    }
    let worktrees = core.worktree_rows();
    let worktree_id = agent.worktree_id.as_str();
    let Some(worktree) = find(&worktrees, parent(worktree_id), &mut session).await? else {
        return Ok(None);
    };
    let worktree = read_worktree(&worktree)?;
    let ready = worktree.status == WorktreeStatus::Ready;
    let (stored, expected) = worktree_parents(&agent, &sandbox, &workspace, &worktree);
    if !worktree_attached(ready, &stored, &expected) {
        return Ok(None);
    }
    if let Some((_, proof)) = startup {
        if !tree_proved(
            (&worktree.path, &worktree.branch, &worktree.base_commit),
            (
                &proof.worktree_path,
                &proof.worktree_branch,
                &proof.worktree_base_commit,
            ),
        ) {
            return Ok(None);
        }
    }
    // A Sandbox reopen advances the conversation to at least the replacement
    // boot's generation (or higher if a prior Agent Restart already exceeded it).
    let reopened = (source.reopens)(&sandbox, &attachment.rt_op_id, attachment.authority_fence);
    if let Some(stream) = observed_stream(&row, &agent, &attachment, reopened)? {
        attachment.stream_id = Some(stream);
    }
    let choice = (source.read_choice)(&row, &agent);
    Ok(Some(RuntimeAttachmentWitness {
        choice,
        agent,
        sandbox,
        worktree,
        attachment,
    }))
}

// formal: blocked — Borrow the parents that the Worktree names and those that the Agent has. | Layer 2 identifiers and Rust String borrows | Decided by agent_runtime_attachment::rules::worktree_attached. Each name is borrowed from its own row. | attachment_witness::every_parent_must_agree
fn worktree_parents<'a>(
    agent: &'a Agent,
    sandbox: &'a Sandbox,
    workspace: &'a Workspace,
    worktree: &'a Worktree,
) -> (WorktreeParents<'a>, WorktreeParents<'a>) {
    let stored = WorktreeParents {
        sandbox: worktree.sandbox_id.as_str(),
        workspace: worktree.workspace_id.as_str(),
        agent: worktree.agent_id.as_ref().map(|agent| agent.as_str()),
    };
    let expected = WorktreeParents {
        sandbox: sandbox.id.as_str(),
        workspace: workspace.id.as_str(),
        agent: Some(agent.id.as_str()),
    };
    (stored, expected)
}

// formal: blocked — Find the first command of a startup only after its release by this claim. | MongoDB filter and Kit integer conversion | The filter names the command, the Agent, the operation, its key and its fence, and leaves out a command that still waits. A startup without a first command needs none. | attachment_witness::a_first_command_must_be_released_by_its_startup
async fn first_command_released(
    core: &CoreStore,
    agent: &Agent,
    claim: &AgentStartupClaim,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let Some(command) = &claim.first_command else {
        return Ok(true);
    };
    let fence = i64::try_from(claim.lease.op_fence).map_err(|_| invalid())?;
    let key = claim
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let released = core
        .command_rows()
        .find_one(doc! {
            "_id": command.envelope.command_id.as_str(),
            "agent_id": agent.id.as_str(),
            "startup_operation.op_id": &claim.lease.op_id,
            "startup_operation.admission_key": key.as_str(),
            "startup_release_fence": fence,
            "status": {"$exists": true, "$ne": "pending_startup"},
        })
        .projection(doc! {"_id": 1})
        .session(session)
        .await
        .map_err(unavailable)?;
    Ok(released.is_some())
}

// formal: core — Take the stream of the checkpoint for this Agent and generation, and refuse one that contradicts the attachment. | Layer 2 checkpoint and UUID parser | A checkpoint of another conversation gives no stream. Also decided by agent_runtime_attachment::rules::output_attached. | agent_runtime_attachment::rules::stream_kept
fn observed_stream(
    row: &Document,
    agent: &Agent,
    attachment: &RuntimeAttachment,
    reopened: bool,
) -> Result<Option<Uuid>, SandboxStoreError> {
    let Some(checkpoint) = checkpoint::read(row)? else {
        return Ok(None);
    };
    if !output_attached(
        checkpoint.matches(agent),
        checkpoint.runtime_generation,
        attachment.conversation_generation,
        reopened,
        attachment.provision_generation,
    ) {
        return Ok(None);
    }
    let Some(output) = checkpoint.output else {
        return Ok(None);
    };
    let stream = parse_stream(&output.stream_id)?;
    let pinned = attachment.stream_id.map(|pinned| pinned.as_u128());
    if !stream_kept(pinned, stream.as_u128()) {
        return Err(invalid());
    }
    Ok(Some(stream))
}

// formal: blocked — Read one row on the session of the caller. | MongoDB driver | The filter is passed unchanged, and a driver error is unavailable. | attachment_witness::the_rows_are_read_on_one_session
async fn find(
    rows: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    let row = rows.find_one(filter).session(session).await;
    row.map_err(unavailable)
}

// formal: blocked — Report an error as an unavailable store with its text. | Rust Display and String | The text is copied unchanged. | attachment_witness::only_a_current_owner_gets_a_witness
fn unavailable(error: impl Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

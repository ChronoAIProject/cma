//! Read the receiver identity committed alongside the Agent conversation.
pub(crate) use cma_core_store::agent_runtime_attachment::{decode, RuntimeAttachment, FIELD};
use cma_core_store::agent_runtime_attachment::{
    invalid, matches_startup, parse_stream,
    rules::{
        agent_attached, conversation_attached, output_attached, stream_kept, tree_proved,
        workspace_attached, worktree_attached, WorktreeParents,
    },
};
use layer2_core::agent_ownership::{OwnershipError, OwnershipStore, OwnershipToken};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxStatus, WorkspaceStatus, Worktree, WorktreeStatus,
};
use mongodb::bson::doc;

use super::sandbox_mongo::MongoSandboxStore;

pub(crate) struct RuntimeAttachmentWitness {
    pub(crate) agent: Agent,
    pub(crate) sandbox: Sandbox,
    pub(crate) worktree: Worktree,
    pub(crate) attachment: RuntimeAttachment,
}

impl MongoSandboxStore {
    /// Recheck the live owner on either side of a read-only snapshot. On
    /// startup, additionally verify the exact Phase C witness and operation.
    pub(crate) async fn read_runtime_attachment(
        &self,
        owner: &OwnershipToken,
        startup: Option<(&AgentStartupClaim, &AgentStartupReady)>,
    ) -> Result<Option<RuntimeAttachmentWitness>, SandboxStoreError> {
        let Some(ownership) = &self.agent_ownership else {
            return Ok(None);
        };
        if !current_owner(ownership.as_ref(), owner).await? {
            return Ok(None);
        }
        let attachment = self.runtime_attachment_snapshot(owner, startup).await?;
        if attachment.is_some() && !current_owner(ownership.as_ref(), owner).await? {
            return Ok(None);
        }
        Ok(attachment)
    }

    async fn runtime_attachment_snapshot(
        &self,
        owner: &OwnershipToken,
        startup: Option<(&AgentStartupClaim, &AgentStartupReady)>,
    ) -> Result<Option<RuntimeAttachmentWitness>, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let Some(row) = self
            .agents
            .find_one(doc! {"_id": owner.agent_id.as_str()})
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let agent = super::agents::read_agent(&row)?;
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
            if let Some(command) = &claim.first_command {
                let fence = i64::try_from(claim.lease.op_fence).map_err(|_| invalid())?;
                let key = claim
                    .lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("open_agent_complete");
                let released = self
                    .agent_commands
                    .find_one(doc! {
                        "_id": command.envelope.command_id.as_str(),
                        "agent_id": agent.id.as_str(),
                        "startup_operation.op_id": &claim.lease.op_id,
                        "startup_operation.admission_key": key.as_str(),
                        "startup_release_fence": fence,
                        "status": {"$exists": true, "$ne": "pending_startup"},
                    })
                    .projection(doc! {"_id": 1})
                    .session(&mut session)
                    .await
                    .map_err(unavailable)?;
                if released.is_none() {
                    return Ok(None);
                }
            }
        }
        let Some(sandbox) = self
            .sandboxes
            .find_one(doc! {"_id": agent.sandbox_id.as_str(), "owner": agent.owner.as_str()})
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let sandbox = super::sandboxes::read_sandbox(&sandbox)?;
        if sandbox.status != SandboxStatus::Active || !attachment.matches_runtime(&sandbox) {
            return Ok(None);
        }
        let Some(workspace) = self
            .workspaces
            .find_one(doc! {"_id": agent.workspace_id.as_str(), "owner": agent.owner.as_str()})
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let workspace = super::workspaces::read_workspace(&workspace)?;
        if !workspace_attached(
            workspace.status == WorkspaceStatus::Ready,
            workspace.sandbox_id.as_str(),
            sandbox.id.as_str(),
        ) {
            return Ok(None);
        }
        let Some(worktree) = self
            .worktrees
            .find_one(doc! {"_id": agent.worktree_id.as_str(), "owner": agent.owner.as_str()})
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let worktree = super::worktrees::read_worktree(&worktree)?;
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
        if !worktree_attached(worktree.status == WorktreeStatus::Ready, &stored, &expected) {
            return Ok(None);
        }
        if startup.is_some_and(|(_, proof)| {
            !tree_proved(
                (&worktree.path, &worktree.branch, &worktree.base_commit),
                (
                    &proof.worktree_path,
                    &proof.worktree_branch,
                    &proof.worktree_base_commit,
                ),
            )
        }) {
            return Ok(None);
        }
        // A Sandbox reopen advances the conversation to at least the replacement
        // boot's generation (or higher if a prior Agent Restart already exceeded it).
        let sandbox_reopen = crate::sandbox::worker::belongs_to_sandbox_reopen(
            &sandbox,
            &attachment.rt_op_id,
            attachment.authority_fence,
        );
        if let Some(output) = super::agent_conversation_store::checkpoint::read(&row)?
            .filter(|checkpoint| {
                output_attached(
                    checkpoint.matches(&agent),
                    checkpoint.runtime_generation,
                    attachment.conversation_generation,
                    sandbox_reopen,
                    attachment.provision_generation,
                )
            })
            .and_then(|checkpoint| checkpoint.output)
        {
            let stream = parse_stream(&output.stream_id)?;
            let pinned = attachment.stream_id.map(|pinned| pinned.as_u128());
            if !stream_kept(pinned, stream.as_u128()) {
                return Err(invalid());
            }
            attachment.stream_id = Some(stream);
        }
        Ok(Some(RuntimeAttachmentWitness {
            agent,
            sandbox,
            worktree,
            attachment,
        }))
    }
}

async fn current_owner(
    ownership: &impl OwnershipStore,
    owner: &OwnershipToken,
) -> Result<bool, SandboxStoreError> {
    match ownership.check(owner).await {
        Ok(()) => Ok(true),
        Err(OwnershipError::Stale) => Ok(false),
        Err(error) => Err(unavailable(error)),
    }
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

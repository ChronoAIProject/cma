//! Read the receiver identity committed alongside the Agent conversation.
use layer2_core::agent_ownership::{OwnershipError, OwnershipStore, OwnershipToken};
use layer2_core::sandbox::agent_io::AdmissionReceipt;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentStatus, Sandbox, SandboxStatus, WorkspaceStatus, Worktree, WorktreeStatus,
};
use mongodb::bson::{self, doc, Bson, Document};
use serde::Deserialize;
use uuid::Uuid;

use super::sandbox_mongo::MongoSandboxStore;

pub(super) const FIELD: &str = "runtime_attachment";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RuntimeAttachment {
    version: i64,
    pub(crate) runtime_id: String,
    pub(crate) provision_generation: u64,
    pub(crate) boot_id: String,
    pub(crate) rt_op_id: String,
    pub(crate) authority_fence: u64,
    pub(crate) conversation_id: String,
    pub(crate) conversation_generation: u64,
    pub(crate) stream_id: Option<Uuid>,
}
impl RuntimeAttachment {
    // formal: blocked — Borrow the full stored attachment and use the UUID's exact bit representation. | UUID | prepared_connection::prepared_readback_keeps_attachment_and_worktree_fields
    pub(crate) fn prepared_readback_frame(
        &self,
    ) -> cma_sandbox_ops::agent_worker::prepared_readback_rules::PreparedAttachmentFrame<'_> {
        cma_sandbox_ops::agent_worker::prepared_readback_rules::PreparedAttachmentFrame {
            version: self.version,
            runtime: &self.runtime_id,
            generation: self.provision_generation,
            boot: &self.boot_id,
            operation: &self.rt_op_id,
            fence: self.authority_fence,
            conversation: &self.conversation_id,
            conversation_generation: self.conversation_generation,
            stream: self.stream_id.map(|stream| stream.as_u128()),
        }
    }
}

pub(crate) struct RuntimeAttachmentWitness {
    pub(crate) agent: Agent,
    pub(crate) sandbox: Sandbox,
    pub(crate) worktree: Worktree,
    pub(crate) attachment: RuntimeAttachment,
    pub(crate) retained_choices_already_applied: bool,
    pub(super) retained_choice_observation: Option<Bson>,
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
        if !matches!(
            agent.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        ) || agent.requested_stop_reason.is_some()
            || agent.deleted_at.is_some()
            || agent.id != owner.agent_id
        {
            return Ok(None);
        }
        let Some(value) = row.get(FIELD) else {
            return Ok(None);
        };
        let mut attachment = decode(value.as_document().ok_or_else(invalid)?)?;
        if agent.conversation.conversation_id.as_deref() != Some(&attachment.conversation_id)
            || agent.conversation.runtime_generation != Some(attachment.conversation_generation)
        {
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
        if workspace.status != WorkspaceStatus::Ready || workspace.sandbox_id != sandbox.id {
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
        if worktree.status != WorktreeStatus::Ready
            || worktree.sandbox_id != sandbox.id
            || worktree.workspace_id != workspace.id
            || worktree.agent_id.as_ref() != Some(&agent.id)
        {
            return Ok(None);
        }
        if startup.is_some_and(|(_, proof)| {
            worktree.path != proof.worktree_path
                || worktree.branch != proof.worktree_branch
                || worktree.base_commit != proof.worktree_base_commit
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
                checkpoint.matches(&agent)
                    && checkpoint.runtime_generation == attachment.conversation_generation
                    && (!sandbox_reopen
                        || checkpoint.runtime_generation >= attachment.provision_generation)
            })
            .and_then(|checkpoint| checkpoint.output)
        {
            let stream = parse_stream(&output.stream_id)?;
            if attachment.stream_id.is_some_and(|pinned| pinned != stream) {
                return Err(invalid());
            }
            attachment.stream_id = Some(stream);
        }
        let retained_choices_already_applied =
            super::retained_choice_warning::already_applied(&row, &agent);
        let retained_choice_observation = row.get(super::retained_choice_warning::FIELD).cloned();
        Ok(Some(RuntimeAttachmentWitness {
            agent,
            sandbox,
            worktree,
            attachment,
            retained_choices_already_applied,
            retained_choice_observation,
        }))
    }
}

impl RuntimeAttachment {
    pub(super) fn matches_runtime(&self, sandbox: &Sandbox) -> bool {
        sandbox.runtime.as_ref().is_some_and(|runtime| {
            runtime.runtime_id == self.runtime_id
                && runtime.provision_generation == Some(self.provision_generation)
                && runtime.boot_id.as_ref() == Some(&self.boot_id)
        })
    }
}

fn matches_startup(
    row: &Document,
    owner: &OwnershipToken,
    agent: &Agent,
    attachment: &RuntimeAttachment,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
) -> Result<bool, SandboxStoreError> {
    if agent.id != claim.agent.id
        || agent.id != proof.agent_id
        || agent.owner != claim.agent.owner
        || agent.created_at != claim.agent.created_at
        || agent.creation_fingerprint != claim.agent.creation_fingerprint
        || agent.workspace_id != claim.workspace.id
        || agent.worktree_id != claim.worktree.id
        || agent.sandbox_id != claim.sandbox.id
        || claim.receiver_epoch != Some(owner.epoch)
        || claim.lease.owner_member != owner.instance_id
        || attachment.rt_op_id != proof.effect_key
        || attachment.authority_fence != proof.authority_fence
        || attachment.conversation_id != proof.conversation_id
        || attachment.conversation_generation != proof.runtime_generation
        || !attachment.matches_runtime(&claim.sandbox)
    {
        return Ok(false);
    }
    let Ok(lease) = row.get_document("op_lease") else {
        return Ok(false);
    };
    let Ok(settled) = row.get_document("agent_settled_operation") else {
        return Ok(false);
    };
    if generation(lease, "op_fence") != Some(claim.lease.op_fence)
        || lease.contains_key("op_id")
        || generation(settled, "op_fence") != Some(claim.lease.op_fence)
        || settled.get_str("operation_id").ok() != Some(claim.lease.op_id.as_str())
    {
        return Ok(false);
    }
    let Ok(witness) = row.get_document("startup_ready_receipt") else {
        return Ok(false);
    };
    let Some(home_identity) = claim
        .sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok())
    else {
        return Ok(false);
    };
    let provenance: layer3_adapter::wire::v4::MutationProvenance = bson::deserialize_from_document(
        witness
            .get_document("open_provenance")
            .map_err(|_| invalid())?
            .clone(),
    )
    .map_err(|_| invalid())?;
    let source_tree: Worktree = bson::deserialize_from_document(
        witness
            .get_document("worktree_source")
            .map_err(|_| invalid())?
            .clone(),
    )
    .map_err(|_| invalid())?;
    let stored_proof: AgentStartupReady = bson::deserialize_from_document(
        witness
            .get_document("proof")
            .map_err(|_| invalid())?
            .clone(),
    )
    .map_err(|_| invalid())?;
    let first_command: Option<AdmissionReceipt> =
        bson::deserialize_from_bson(witness.get("first_command").ok_or_else(invalid)?.clone())
            .map_err(|_| invalid())?;
    let first_command_hold: Option<String> = bson::deserialize_from_bson(
        witness
            .get("first_command_hold")
            .ok_or_else(invalid)?
            .clone(),
    )
    .map_err(|_| invalid())?;
    Ok(
        witness.get_str("operation_id").ok() == Some(claim.lease.op_id.as_str())
            && witness.get_str("owner_member").ok() == Some(owner.instance_id.as_str())
            && generation(witness, "receiver_epoch") == Some(owner.epoch)
            && generation(witness, "originating_fence") == Some(claim.lease.originating_fence())
            && witness.get_str("agent_created_at").ok() == Some(agent.created_at.as_str())
            && witness.get_str("open_request_sha256").ok()
                == Some(proof.open_request_sha256.as_str())
            && provenance.originating_fence == claim.lease.originating_fence()
            && provenance.runtime.sandbox_id == claim.sandbox.id.as_str()
            && provenance.runtime.generation == attachment.provision_generation
            && provenance.runtime.boot_id == attachment.boot_id
            && provenance.runtime.home_identity == home_identity
            && provenance.workspace_id.as_deref() == Some(claim.workspace.id.as_str())
            && source_tree == claim.worktree
            && first_command == claim.first_command
            && first_command_hold == claim.first_command_hold
            && stored_proof == *proof,
    )
}

fn generation(row: &Document, key: &str) -> Option<u64> {
    row.get_i64(key)
        .ok()
        .and_then(|value| value.try_into().ok())
}

pub(super) fn decode(row: &Document) -> Result<RuntimeAttachment, SandboxStoreError> {
    for key in [
        "version",
        "provision_generation",
        "authority_fence",
        "conversation_generation",
    ] {
        if row.get_i64(key).map_err(|_| invalid())? <= 0 {
            return Err(invalid());
        }
    }
    let stream_id = match row.get("stream_id") {
        Some(bson::Bson::Null) => None,
        Some(bson::Bson::String(stream)) => Some(parse_stream(stream)?),
        _ => return Err(invalid()),
    };
    let mut fields = row.clone();
    fields.remove("stream_id");
    let mut attachment: RuntimeAttachment =
        bson::deserialize_from_document(fields).map_err(|_| invalid())?;
    attachment.stream_id = stream_id;
    if attachment.version != 1
        || !valid_identity(&attachment.runtime_id, 512)
        || !valid_identity(&attachment.conversation_id, 512)
        || !hex(&attachment.boot_id, 32)
        || !hex(&attachment.rt_op_id, 64)
    {
        return Err(invalid());
    }
    Ok(attachment)
}

fn valid_identity(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_len
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn parse_stream(stream: &str) -> Result<Uuid, SandboxStoreError> {
    Uuid::parse_str(stream)
        .ok()
        .filter(|id| !id.is_nil() && id.to_string() == stream)
        .ok_or_else(invalid)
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

fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid persisted Agent runtime attachment".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Document {
        doc! {
            "version": 1_i64, "runtime_id": "runtime-fixture", "provision_generation": 6_i64,
            "boot_id": "a".repeat(32), "rt_op_id": "b".repeat(64), "authority_fence": 9_i64,
            "conversation_id": "conversation-fixture", "conversation_generation": 8_i64,
            "stream_id": "2048fdcc-f81d-401f-8f45-8c5f9c468770",
        }
    }

    #[test]
    fn runtime_attachment_decodes_distinct_receiver_and_conversation_generations() {
        let witness = decode(&row()).unwrap();
        assert_eq!(witness.provision_generation, 6);
        assert_eq!(witness.conversation_generation, 8);
        assert_eq!(witness.authority_fence, 9);
        assert_eq!(
            witness.stream_id.unwrap().to_string(),
            row().get_str("stream_id").unwrap()
        );
        let mut no_stream = row();
        no_stream.insert("stream_id", bson::Bson::Null);
        assert!(decode(&no_stream).unwrap().stream_id.is_none());
    }

    #[test]
    fn runtime_attachment_rejects_bad_shape_and_stream() {
        for (key, value) in [
            ("version", bson::Bson::Int64(2)),
            ("provision_generation", bson::Bson::Int32(6)),
            ("authority_fence", bson::Bson::Int64(0)),
            ("boot_id", "not-a-boot-id".into()),
            ("rt_op_id", "b".repeat(63).into()),
            ("conversation_id", " unbound".into()),
            ("stream_id", Uuid::nil().to_string().into()),
            ("stream_id", "2048FDCC-F81D-401F-8F45-8C5F9C468770".into()),
        ] {
            let mut corrupt = row();
            corrupt.insert(key, value);
            assert!(decode(&corrupt).is_err(), "accepted bad {key}");
        }
        let mut missing = row();
        missing.remove("stream_id");
        assert!(decode(&missing).is_err());
    }
}

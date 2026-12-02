use super::publication::{ImageUpdatePublication, ImageUpdateReopenChanges};
use super::{conflict, signed, ApplyError, MongoSandboxStore};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_controls::atomic_pause_revive::RetainedAgentPublication;
use crate::store::MongoSandboxCredentialStore;
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, SandboxCredentialAuthority};
use layer2_core::AgentId;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;
use std::collections::BTreeMap;

pub(super) fn recovery_pause_key(ctx: &OperationContext) -> String {
    ctx.keys()
        .supervisor_operation_key("update.recovery_resume_pause")
        .to_string()
}

/// Qualify the exact Op 8 receipt and its deterministic Pause successor.
/// The Pause lease may already have renewed or been taken over.
pub(super) fn recovery_pause_replay(
    ctx: &OperationContext,
    publication: &ImageUpdatePublication<'_>,
) -> Result<Document, ApplyError> {
    let number =
        |value| signed(value, "recovery Pause fence or generation").map_err(super::corrupt);
    let fence = number(ctx.lease.op_fence)?;
    let next = number(ctx.lease.op_fence.checked_add(1).ok_or_else(conflict)?)?;
    Ok(doc! {
        "_id": ctx.resource_id(),
        "op_image_update_result.operation_id": &ctx.lease.op_id,
        "op_image_update_result.write_fence": fence,
        "op_image_update_result.generation": number(publication.dispatch.receiver.generation)?,
        "op_image_update_result.receipt_sha256": publication.receipt_sha256,
        "op_image_update_result.rollback": publication.rollback.is_some(),
        "op_lease.op_kind": "pause_sandbox",
        "op_lease.op_id": recovery_pause_key(ctx),
        "$expr": {"$eq": [{"$ifNull": ["$op_lease.admitted_fence", "$op_lease.op_fence"]}, next]},
    })
}

type LegacyAgentChange<'a> = (
    &'a Document,
    &'a Agent,
    &'a SandboxLifecycleAgentMutation,
    Option<&'a Document>,
);

pub(in crate::store) struct ImageUpdateReopenCompanions<'a> {
    pub(super) ctx: &'a OperationContext,
    pub(super) before: &'a Sandbox,
    pub(super) after: &'a Sandbox,
    pub(super) authority: &'a SandboxCredentialAuthority,
    pub(super) custody: &'a MongoSandboxCredentialStore,
    pub(super) rollback: bool,
    pub(super) legacy: Vec<LegacyAgentChange<'a>>,
    pub(super) tombstones: &'a [RetainedDirectoryTombstone],
}

impl ImageUpdateReopenCompanions<'_> {
    pub(in crate::store) async fn record(
        self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let material = self
            .custody
            .get_in_session(&self.before.id, self.authority.generation, session)
            .await
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string())))?
            .ok_or_else(conflict)?;
        if material.sandbox_id != self.before.id
            || material.owner != self.before.owner
            || material.source != self.before.credential.source
            || material.authority != *self.authority
            || !material.matches_source()
            || !material.matches_connection(self.before)
            || self.after.credential != self.before.credential
            || self.before.credential.current.as_ref() != Some(self.authority)
            || self.before.credential.pending.is_some()
        {
            return Err(conflict());
        }
        let operation_id = &self.ctx.lease.op_id;
        for (row, agent, change, attachment) in self.legacy {
            let kind = if self.rollback {
                RetainedAgentPublication::UpdateRollback(attachment, operation_id)
            } else {
                RetainedAgentPublication::UpdateTarget(attachment, operation_id)
            };
            store
                .publish_legacy_retained_agent(
                    session,
                    row,
                    agent,
                    change,
                    &self.after.updated_at,
                    kind,
                )
                .await?;
        }
        store
            .clear_retained_reopen_tombstones(
                session,
                self.after,
                self.ctx.lease.op_fence,
                self.tombstones,
            )
            .await?;
        store
            .append_image_update_status(session, self.before, self.after)
            .await
    }
}

pub(super) fn attachment_fields(
    ctx: &OperationContext,
    current: &[Agent],
    changes: &ImageUpdateReopenChanges,
) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let binding = changes.next.runtime.as_ref().ok_or_else(conflict)?;
    let generation = binding.provision_generation.ok_or_else(conflict)?;
    let generation_bson = super::signed(generation, "attachment generation").map_err(corrupt)?;
    changes.attachments.iter().map(|(id, proof)| {
        let agent = changes.agents.iter().find(|change| &change.agent.id == id)
            .map(|change| &change.agent).ok_or_else(conflict)?;
        let child_lease = current.iter().find(|agent| &agent.id == id)
            .and_then(Agent::operation_lease)
            .ok_or_else(conflict)?;
        if child_lease.op_kind != MajorOpKind::UpdateSandboxImage
            || child_lease.op_id != ctx.lease.op_id
            || agent.status != AgentStatus::Ready
            || agent.owner != changes.next.owner || agent.sandbox_id != changes.next.id
            || proof.slot.as_str() != id.as_str() || proof.runtime.0 != binding.runtime_id
            || binding.boot_id.as_ref() != Some(&proof.boot_id)
            || proof.authority_fence != ctx.lease.op_fence
            || proof.rt_op_id.is_empty()
            || agent.conversation.conversation_id.as_deref() != Some(proof.conversation_id.0.as_ref())
            || agent.conversation.runtime_generation != Some(generation)
        {
            return Err(conflict());
        }
        Ok((id.clone(), doc! {
            "version": 1_i64,
            "runtime_id": &proof.runtime.0,
            "provision_generation": generation_bson,
            "boot_id": &proof.boot_id,
            "rt_op_id": &proof.rt_op_id,
            "authority_fence": super::signed(proof.authority_fence, "attachment fence").map_err(corrupt)?,
            "conversation_id": proof.conversation_id.0.as_ref(),
            "conversation_generation": generation_bson,
            "stream_id": proof.stream_id.map(|stream| stream.to_string()),
        }))
    }).collect()
}

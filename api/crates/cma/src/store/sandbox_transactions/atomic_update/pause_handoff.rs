use super::publication::{ImageUpdatePublication, ImageUpdateReopenChanges};
use super::{conflict, corrupt, ApplyError, MongoSandboxStore};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_controls::atomic_pause_revive::RetainedAgentPublication;
use crate::store::MongoSandboxCredentialStore;
use cma_core_store::sandbox_transactions::recovery_pause::{
    self, RecoveryPauseHandoff, RecoveryPauseReceipt,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentStatus, Sandbox, SandboxCredentialAuthority, SandboxRecoveryPause,
};
use layer2_core::AgentId;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;
use std::collections::BTreeMap;

pub(super) use cma_core_store::sandbox_transactions::recovery_pause::{
    recovery_pause_identity, recovery_pause_key,
};

/// Name the published update of the exact receipt that its Pause follows.
pub(super) fn recovery_pause_replay(
    ctx: &OperationContext,
    publication: &ImageUpdatePublication<'_>,
    expected_pause: Option<&SandboxRecoveryPause>,
) -> Result<RecoveryPauseReceipt, ApplyError> {
    let dispatch = publication.dispatch;
    recovery_pause::recovery_pause_replay(
        ctx,
        RecoveryPauseHandoff {
            generation: dispatch.receiver.generation,
            runtime_id: &dispatch.runtime_id,
            boot_id: &dispatch.receiver.boot_id,
            dispatch_sha256: &dispatch.payload_sha256,
            dispatch,
            receipt_sha256: publication.receipt_sha256,
            rollback: publication
                .rollback
                .as_ref()
                .map(|(proof, cause)| (proof, *cause)),
        },
        expected_pause,
    )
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
            publish_legacy_agent(
                store,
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
            .append_image_update_status(session, self.before, self.after, self.rollback)
            .await
    }
}

/// Allocate one legacy Agent publication before the companion record polls
/// it, so that frame does not reserve the publication's construction
/// temporary. Other legacy publication callers keep their direct await.
fn publish_legacy_agent<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut ClientSession,
    row: &'a Document,
    agent: &'a Agent,
    change: &'a SandboxLifecycleAgentMutation,
    at: &'a str,
    publication: RetainedAgentPublication<'a>,
) -> BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(store.publish_legacy_retained_agent(session, row, agent, change, at, publication))
}

pub(super) fn attachment_fields(
    ctx: &OperationContext,
    rows: &[Document],
    current: &[Agent],
    changes: &ImageUpdateReopenChanges,
) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let binding = changes.next.runtime.as_ref().ok_or_else(conflict)?;
    let generation = binding.provision_generation.ok_or_else(conflict)?;
    let generation_bson = super::signed(generation, "attachment generation").map_err(corrupt)?;
    changes.attachments.iter().map(|(id, proof)| {
        let agent = changes.agents.iter().find(|change| &change.agent.id == id)
            .map(|change| &change.agent).ok_or_else(conflict)?;
        let (row, previous) = rows
            .iter()
            .zip(current)
            .find(|(_, previous)| &previous.id == id)
            .ok_or_else(conflict)?;
        let child_lease = previous.operation_lease().ok_or_else(conflict)?;
        let conversation_generation = previous
            .conversation
            .runtime_generation
            .filter(|value| *value > 0)
            .and_then(|value| value.checked_add(1))
            .map(|value| value.max(generation))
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
            || agent.conversation.runtime_generation != Some(conversation_generation)
        {
            return Err(conflict());
        }
        let conversation_generation_bson =
            super::signed(conversation_generation, "attachment conversation generation")
                .map_err(corrupt)?;
        let stream_id = crate::store::agent_conversation_store::checkpoint::reopened_stream(
            row, previous, agent, conversation_generation,
        )
        .map_err(ApplyError::Domain)?;
        Ok((id.clone(), doc! {
            "version": 1_i64,
            "runtime_id": &proof.runtime.0,
            "provision_generation": generation_bson,
            "boot_id": &proof.boot_id,
            "rt_op_id": &proof.rt_op_id,
            "authority_fence": super::signed(proof.authority_fence, "attachment fence").map_err(corrupt)?,
            "conversation_id": proof.conversation_id.0.as_ref(),
            "conversation_generation": conversation_generation_bson,
            "stream_id": stream_id,
        }))
    }).collect()
}

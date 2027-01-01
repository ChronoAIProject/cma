//! Publish what a reopened image update changes beside its Sandbox.

use std::collections::BTreeMap;

use super::image_update_batch::ImageUpdateBatchDispatch;
use super::image_update_reopen_rules::{
    first_update_agent, reopened_credential_kept, update_attachment_admitted, ReopeningUpdate,
};
use super::image_update_terminal::UpdateStatusCalls;
use super::image_update_terminal_rules::ended_phase;
use super::operation_phase::{SandboxPhaseStore, SandboxPhases};
use super::recovery_pause::RecoveryPauseHandoff;
use super::retained_agents::AgentChange;
use super::revive_publication::attachments::stored_attachment;
use super::revive_publication::rules::{
    next_conversation_generation, AnsweredAgent, ReopenedAgent,
};
use super::revive_publication::{CredentialCustody, RevivePublicationCalls};
use super::{conflict, corrupt, ApplyError};
use crate::retained_provider_readback::revive_readback::RetainedReviveRecords;
use crate::retained_revive_agents::RetainedAgentPublication;
use crate::sandbox_custody_validation::ReviveCredentialCheck;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{OperationContext, QuiescenceProof, RollbackCause};
use cma_sandbox_domain::OpExecPhase;
use layer2_core::sandbox::store::SandboxLifecycleAgentMutation;
use layer2_core::sandbox::{Agent, Sandbox, SandboxCredentialAuthority};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::Document;
use mongodb::ClientSession;

/// The batch of one leg, its receipt and the credential that it keeps.
pub struct ImageUpdatePublication<'a, C> {
    pub dispatch: &'a ImageUpdateBatchDispatch,
    pub receipt_sha256: &'a str,
    pub custody: &'a C,
    pub credential: &'a SandboxCredentialAuthority,
    pub rollback: Option<(QuiescenceProof, RollbackCause)>,
}

/// What the answer of the receiver makes of the rows that were read.
pub struct ImageUpdateReopenChanges {
    pub next: Sandbox,
    pub agents: Vec<SandboxLifecycleAgentMutation>,
    pub attachments: BTreeMap<AgentId, HostedAttachmentIdentity>,
    pub tombstones: Vec<RetainedDirectoryTombstone>,
}

/// One Agent without log segments, with its row and its attachment.
pub type LegacyAgentChange<'a> = (
    &'a Document,
    &'a Agent,
    &'a SandboxLifecycleAgentMutation,
    Option<&'a Document>,
);

/// What is written beside the reopened Sandbox in the same transaction.
pub struct ImageUpdateReopenCompanions<'a, C> {
    pub ctx: &'a OperationContext,
    pub before: &'a Sandbox,
    pub after: &'a Sandbox,
    pub authority: &'a SandboxCredentialAuthority,
    pub custody: &'a C,
    pub rollback: bool,
    pub legacy: Vec<LegacyAgentChange<'a>>,
    pub tombstones: &'a [RetainedDirectoryTombstone],
}

/// Name the published update that its Pause follows.
// formal: no decision — Borrow the dispatch, the receipt and the rollback of one publication.
pub fn published_update<'a, C>(
    publication: &'a ImageUpdatePublication<'_, C>,
) -> RecoveryPauseHandoff<'a, ImageUpdateBatchDispatch> {
    let dispatch = publication.dispatch;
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
    }
}

/// Name the leg that an Agent is published for.
// formal: core — A rolled back update returns the Agent to the original, a finished one keeps it on the target. | sandbox_transactions::image_update_terminal_rules::ended_phase
pub fn reopened_agent<'a>(
    rolled_back: bool,
    attachment: Option<&'a Document>,
    operation: &'a str,
) -> RetainedAgentPublication<'a> {
    match ended_phase(rolled_back) {
        OpExecPhase::FencingRollback => {
            RetainedAgentPublication::UpdateRollback(attachment, operation)
        }
        _ => RetainedAgentPublication::UpdateTarget(attachment, operation),
    }
}

/// Refuse a credential that the reopened Sandbox would not keep.
#[doc(hidden)]
// formal: core — Compare custody with the rotating Sandbox, with the published authority and with the reopened Sandbox. | sandbox_transactions::image_update_reopen_rules::reopened_credential_kept
pub fn require_kept_credential(
    stored: &CredentialCustody,
    (before, after): (&Sandbox, &Sandbox),
    authority: &SandboxCredentialAuthority,
) -> Result<(), ApplyError> {
    if reopened_credential_kept(
        (stored.sandbox_id.as_str(), stored.owner.as_str()),
        (before.id.as_str(), before.owner.as_str()),
        |check| match check {
            ReviveCredentialCheck::SourceIdentity => stored.source == before.credential.source,
            ReviveCredentialCheck::AuthorityIdentity => stored.authority == *authority,
            ReviveCredentialCheck::SourceMaterial => stored.source_is_valid,
            ReviveCredentialCheck::Connection => stored.connection_matches,
            ReviveCredentialCheck::NextAuthority => {
                before.credential.current.as_ref() == Some(authority)
            }
        },
        || after.credential == before.credential,
        before.credential.pending.as_ref(),
    ) {
        Ok(())
    } else {
        Err(conflict())
    }
}

/// The stored attachment of every Agent that the receiver of this leg answered for.
// formal: blocked — Compare every answer with the held Agent and the reopened Sandbox, then encode it. | BSON and Layer 2 aggregates | Decided by sandbox_transactions::image_update_reopen_rules::first_update_agent, sandbox_transactions::image_update_reopen_rules::update_attachment_admitted and sandbox_transactions::revive_publication::rules::next_conversation_generation. | image_update_reopen::a_reopened_agent_needs_the_proof_of_its_update
pub fn attachment_fields(
    ctx: &OperationContext,
    rows: &[Document],
    current: &[Agent],
    changes: &ImageUpdateReopenChanges,
) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let (sandbox, update) = (&changes.next, &ctx.lease);
    let runtime = sandbox.runtime.as_ref().ok_or_else(conflict)?;
    let generation = runtime.provision_generation.ok_or_else(conflict)?;
    let stored_generation = signed(generation, "attachment generation").map_err(corrupt)?;
    let mut fields = BTreeMap::new();
    let reopened_ids: Vec<_> = changes
        .agents
        .iter()
        .map(|change| change.agent.id.as_str())
        .collect();
    let held_ids: Vec<_> = rows
        .iter()
        .zip(current)
        .map(|(_, agent)| agent.id.as_str())
        .collect();
    for (id, answer) in &changes.attachments {
        let reopened = first_update_agent(&reopened_ids, id.as_str()).ok_or_else(conflict)?;
        let agent = &changes.agents[reopened].agent;
        let held_index = first_update_agent(&held_ids, id.as_str()).ok_or_else(conflict)?;
        let (row, previous) = (&rows[held_index], &current[held_index]);
        let held = previous.operation_lease().ok_or_else(conflict)?;
        let conversation_generation =
            next_conversation_generation(previous.conversation.runtime_generation, generation)
                .ok_or_else(conflict)?;
        let reopening = ReopeningUpdate {
            held_kind: held.op_kind,
            held_operation: &held.op_id,
            operation: &update.op_id,
            fence: update.op_fence,
        };
        let answered = AnsweredAgent {
            agent: answer.slot.as_str(),
            runtime: &answer.runtime.0,
            boot: &answer.boot_id,
            fence: answer.authority_fence,
            operation: &answer.rt_op_id,
            conversation: answer.conversation_id.0.as_ref(),
        };
        let reopened = ReopenedAgent {
            agent: id.as_str(),
            status: agent.status,
            conversation: agent.conversation.conversation_id.as_deref(),
            conversation_generation: agent.conversation.runtime_generation,
            runtime: &runtime.runtime_id,
            boot: runtime.boot_id.as_deref(),
        };
        if !update_attachment_admitted(
            reopening,
            (agent.sandbox_id.as_str(), agent.owner.as_str()),
            (sandbox.id.as_str(), sandbox.owner.as_str()),
            answered,
            reopened,
            conversation_generation,
        ) {
            return Err(conflict());
        }
        let generations = (stored_generation, conversation_generation);
        let attachment = stored_attachment(row, (previous, agent), answer, generations)?;
        fields.insert(id.clone(), attachment);
    }
    Ok(fields)
}

impl CoreStore {
    /// Check the credential in custody, then publish the Agents without log
    /// segments, the deleted directories and the status, in this order.
    // formal: blocked — Write the companions of a reopened Sandbox in its transaction. | MongoDB transaction | Decided by sandbox_transactions::image_update_reopen_rules::reopened_credential_kept. | image_update_reopen::the_credential_is_checked_before_any_write
    pub async fn record_update_reopen<S, C, L>(
        &self,
        store: &S,
        session: &mut ClientSession,
        input: ImageUpdateReopenCompanions<'_, C>,
        (calls, status): (&RevivePublicationCalls<S, C, L>, &UpdateStatusCalls<S>),
    ) -> Result<(), ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
    {
        let (before, after) = (input.before, input.after);
        let generation = input.authority.generation;
        let stored = (calls.credential)(input.custody, session, before, generation)
            .await?
            .ok_or_else(conflict)?;
        require_kept_credential(&stored, (before, after), input.authority)?;
        let update = &input.ctx.lease;
        for (row, current, change, attachment) in input.legacy {
            let agent = AgentChange {
                current,
                change,
                at: &after.updated_at,
            };
            let publication = reopened_agent(input.rollback, attachment, &update.op_id);
            // The publication is allocated before it is polled, so that this
            // frame does not reserve its construction temporary.
            Box::pin(self.publish_unsegmented_agent(
                store,
                session,
                row,
                agent,
                publication,
                &calls.agents,
            ))
            .await?;
        }
        (calls.clear_tombstones)(store, session, after, update.op_fence, input.tombstones).await?;
        let phases = SandboxPhases {
            store,
            status: "rotating",
        };
        phases
            .append_image_update_status(
                session,
                before,
                after,
                &update.op_id,
                input.rollback,
                status,
            )
            .await
    }
}

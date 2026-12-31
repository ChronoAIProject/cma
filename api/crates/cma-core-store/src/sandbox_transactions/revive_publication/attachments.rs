//! Bind every ready Agent to the receiver that answered for it.

use std::collections::BTreeMap;

use crate::conversation_checkpoint_storage::reopened_stream;
use crate::sandbox_transactions::{conflict, corrupt, ApplyError};
use cma_kit_mongo::signed;
use layer2_core::sandbox::store::SandboxLifecycleMutation;
use layer2_core::sandbox::Agent;
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use mongodb::bson::{doc, Document};

use super::rules::{
    attached_generation, attachment_is_proved, is_first_attachment, next_conversation_generation,
    revived_agent_is_own, AnsweredAgent, ReopenedAgent,
};

/// The stored attachment of every Agent that the receiver answered for.
// formal: blocked — Compare every answer with the stored Agent and the published Sandbox, then encode it. | BSON and Layer 2 aggregates | Decided by sandbox_transactions::revive_publication::rules::attachment_is_proved, sandbox_transactions::revive_publication::rules::next_conversation_generation and sandbox_transactions::revive_publication::rules::is_first_attachment. | revive_publication::a_receiver_is_attached_only_with_its_whole_proof
#[doc(hidden)]
pub fn attachment_fields(
    rows: &[Document],
    current: &[Agent],
    mutation: &SandboxLifecycleMutation,
    answers: Vec<(AgentId, HostedAttachmentIdentity)>,
) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let sandbox = &mutation.sandbox;
    let runtime = sandbox.runtime.as_ref().ok_or_else(conflict)?;
    let generation = attached_generation(runtime.provision_generation).ok_or_else(conflict)?;
    let stored_generation = signed(generation, "attachment generation").map_err(corrupt)?;
    let mut fields = BTreeMap::new();
    for (id, answer) in answers {
        let agent = mutation
            .agents
            .iter()
            .map(|change| &change.agent)
            .find(|agent| agent.id == id)
            .ok_or_else(conflict)?;
        let (row, previous) = rows
            .iter()
            .zip(current)
            .find(|(_, previous)| previous.id == id)
            .ok_or_else(conflict)?;
        let conversation_generation =
            next_conversation_generation(previous.conversation.runtime_generation, generation)
                .ok_or_else(conflict)?;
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
        let own = revived_agent_is_own(
            (agent.sandbox_id.as_str(), agent.owner.as_str()),
            (sandbox.id.as_str(), sandbox.owner.as_str()),
        );
        if !own || !attachment_is_proved(answered, reopened, conversation_generation) {
            return Err(conflict());
        }
        let conversation = signed(
            conversation_generation,
            "attachment conversation generation",
        )
        .map_err(corrupt)?;
        let stream = reopened_stream(row, previous, agent, conversation_generation)
            .map_err(ApplyError::Domain)?;
        let fence = signed(answer.authority_fence, "attachment fence").map_err(corrupt)?;
        let attachment = doc! {
            "version": 1_i64,
            "runtime_id": answer.runtime.0,
            "provision_generation": stored_generation,
            "boot_id": answer.boot_id,
            "rt_op_id": answer.rt_op_id,
            "authority_fence": fence,
            "conversation_id": answer.conversation_id.0.as_ref(),
            "conversation_generation": conversation,
            "stream_id": stream,
        };
        if !is_first_attachment(fields.insert(id, attachment)) {
            return Err(conflict());
        }
    }
    Ok(fields)
}

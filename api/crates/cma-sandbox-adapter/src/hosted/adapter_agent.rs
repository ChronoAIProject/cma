//! Numbered Agent mutations and their exact receipts.
use super::{
    adapter::{mutation_receipt, Refusal},
    adapter_access::{conversation_size, purge_slot, restart_lineage, stopped_slot},
};
use cma_runtime_wire::{wire::v4::*, AgentSkillInstallReceipt, ConversationId};
use std::future::Future;

// formal: blocked — Run Wire and path validators on the actual prepared resources. | Wire and std::path | mutation_receipt and prepared_agent_resources::validate_receipt keep both authority and resources. | v4_hosted_open_replay_requires_its_original_live_writer
pub fn check_open<E: From<Refusal>>(
    home: &str,
    request: &OpenAgentCompleteRequest,
    response: &OpenAgentCompleteResponse,
) -> Result<(), E> {
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if !super::prepared_agent_resources::validate_receipt(
        home,
        &request.request.resources,
        &response.receipt.resources,
        Some(&request.request.rt_op_id),
    ) {
        return Err(Refusal::Rejected("runtime returned mismatched agent resources").into());
    }
    if !valid_conversation(&response.receipt.conversation_id) {
        return Err(Refusal::Rejected("open returned an invalid conversation ID").into());
    }
    Ok(())
}

// formal: blocked — Compare the complete original slot and conversation returned by Wire. | Unicode and typed receipt | restart_lineage rejects either changed component. | v4_hosted_open_replay_requires_its_original_live_writer
pub fn check_restart<E: From<Refusal>>(
    request: &RestartAgentRequest,
    response: &RestartAgentResponse,
) -> Result<(), E> {
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    let expected = &request.request.agent;
    let actual = &response.receipt.reopened;
    if !restart_lineage(
        (
            expected.agent_id.as_str(),
            expected.conversation_id.0.as_ref(),
        ),
        (actual.agent_id.as_str(), actual.conversation_id.0.as_ref()),
    ) || !valid_conversation(&actual.conversation_id)
    {
        return Err(Refusal::Rejected("restart returned another agent conversation").into());
    }
    Ok(())
}

// formal: blocked — Check Unicode whitespace and control characters after the byte bound. | Rust Unicode tables | conversation_size chooses the same inclusive byte range. | v4_hosted_open_replay_requires_its_original_live_writer
pub fn valid_conversation(value: &ConversationId) -> bool {
    let id: &str = value.0.as_ref();
    conversation_size(id.len()) && id.trim() == id && !id.chars().any(char::is_control)
}

// formal: blocked — Preserve the original target read, provider effect and receipt sequence. | Provider Future and Wire values | purge_slot checks the actual returned identity. | v4_hosted_open_replay_requires_its_original_live_writer
pub async fn purge<E: From<Refusal>>(
    request: &PurgeAgentSlotRequest,
    target: impl Future<Output = Result<(), E>>,
    dispatch: impl AsyncFnOnce() -> Result<PurgeAgentSlotResponse, E>,
) -> Result<PurgeAgentSlotResponse, E> {
    target.await?;
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if !purge_slot(
        request.request.slot.as_str(),
        response.receipt.slot.as_str(),
    ) {
        return Err(Refusal::Rejected("purge returned another agent slot").into());
    }
    Ok(response)
}

// formal: blocked — Preserve the original target read, provider effect and receipt sequence. | Provider Future and Wire values | stopped_slot checks the actual returned identity. | v4_hosted_open_replay_requires_its_original_live_writer
pub async fn stop<E: From<Refusal>>(
    request: &StopAgentRequest,
    target: impl Future<Output = Result<(), E>>,
    dispatch: impl AsyncFnOnce() -> Result<StopAgentResponse, E>,
) -> Result<StopAgentResponse, E> {
    target.await?;
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if !stopped_slot(
        request.request.slot.as_str(),
        response.receipt.slot.as_str(),
        response.receipt.live_processes,
    ) {
        return Err(Refusal::Rejected("stop did not prove the exact slot is empty").into());
    }
    Ok(response)
}

// formal: blocked — Preserve the original target read, provider effect and receipt sequence. | Provider Future and Wire values | mutation_receipt checks the actual returned identity. | hosted::receipt_tests
pub async fn install_skill<E: From<Refusal>>(
    request: &InstallSkillRequest,
    target: impl Future<Output = Result<(), E>>,
    dispatch: impl AsyncFnOnce() -> Result<InstallSkillResponse, E>,
) -> Result<InstallSkillResponse, E> {
    target.await?;
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if response.receipt.installed
        != AgentSkillInstallReceipt::from_request(&request.request.install)
    {
        return Err(Refusal::Rejected("runtime returned another skill installation").into());
    }
    Ok(response)
}

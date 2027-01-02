use cma_core_store::agent_commands::{
    command_custody_rules::{plain_interrupt_response, plain_interrupt_target},
    ledger_rules::sole_operation_row,
};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentOwner, CommandLedgerError, CommandReservation,
    TargetedControlReservation, TargetedResponse,
};
use layer2_core::sandbox::Agent;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{apply::cancel_document, fences};
use crate::store::agent_commands::{records, ApplyError};
use crate::store::sandbox_mongo::{record_bson, signed, MongoSandboxStore};

// formal: blocked — Bind an ordinary Stop to the unique eligible response read in its original admission session. | MongoDB BSON and typed resource values | Use plain_interrupt_target and plain_interrupt_response, then the existing targeted receipt validation and exact response write fence. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::plain_stop_tests::plain_stop_keeps_the_admitted_response_and_turn
pub(in crate::store::agent_commands) async fn bind_plain_interrupt(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    agent: &Agent,
    command: &AdmittedAgentCommand,
    document: &mut Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, ApplyError> {
    let Some(target) = plain_interrupt_target(
        request.envelope.command.kind(),
        request.envelope.source.kind,
        matches!(request.envelope.owner, AgentOwner::Person { .. }),
        agent.conversation.active_turn,
        agent.conversation.runtime_generation,
    ) else {
        return Ok(None);
    };
    let (turn, generation) = target;
    let (Ok(turn_i64), Ok(generation_i64)) = (
        signed(turn, "interrupt turn"),
        signed(generation, "interrupt Runtime generation"),
    ) else {
        return Ok(None);
    };
    let mut rows = store
        .agent_commands
        .find(doc! {
            "agent_id": agent.id.as_str(),
            "status": {"$in": records::UNFINISHED},
            "record.receipt.envelope.command.type": "message",
            "record.work.dispatch.turn_sequence": turn_i64,
            "record.work.dispatch.runtime_generation": generation_i64,
        })
        .limit(2)
        .session(&mut *session)
        .await?;
    let first = rows.next(&mut *session).await.transpose()?;
    let second = rows.next(&mut *session).await.transpose()?;
    let Ok(Some(row)) = sole_operation_row(first, second) else {
        return Ok(None);
    };
    let Ok(response) = records::read(&row) else {
        return Ok(None);
    };
    let dispatch = response
        .work
        .dispatch
        .as_ref()
        .map(|dispatch| (dispatch.turn_sequence, dispatch.runtime_generation));
    let Some(response_id) = plain_interrupt_response(
        target,
        response.receipt.envelope.command.kind(),
        response.status,
        response.receipt.envelope.has_guild_launch_authority(),
        response.receipt.response_id.as_ref(),
        dispatch,
    ) else {
        return Ok(None);
    };
    let targeted = TargetedControlReservation {
        command: request.clone(),
        target: TargetedResponse {
            response_id: response_id.clone(),
            turn_sequence: turn,
        },
        observed_agent_revision: agent.revision,
        revision_policy: Default::default(),
        agent_created_at: agent.created_at.clone(),
        retry_deadline: None,
    };
    // These checks use the current admission snapshot. No public target or
    // revision was supplied; a legacy or ineligible source keeps its old route.
    if targeted.validate_target(agent, &response).is_err() {
        return Ok(None);
    }
    let binding = targeted.binding_for(&command.receipt.envelope.command_id, &response)?;
    binding.validate_response(command, &response)?;
    let (cancel_fence, response_fence) = fences::response(&response, &row)?;
    let cancel = cancel_document(
        agent,
        &binding,
        &response,
        cancel_fence,
        &command.queue_deadline,
    )?;
    document.insert(
        "explicit_control",
        record_bson(&binding).map_err(|_| CommandLedgerError::Corrupt)?,
    );
    document.insert("turn_cancel", cancel);
    Ok(Some(response_fence))
}

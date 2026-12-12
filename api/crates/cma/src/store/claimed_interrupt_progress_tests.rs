use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
use layer2_core::sandbox::{
    agent_io::{bind_command_dispatch, AgentCommand, CommandClaimRequest, CommandLane},
    store::{AgentConversationMutation, SandboxMutationGuard},
    AgentOperationDelivery, AgentOperationIntent, AgentOperationKind, AgentOperationRecord,
    AgentStatus, RecordedToolOutput,
};

#[test]
fn claimed_interrupt_sequences_after_fenced_tool_progress_on_its_original_turn() {
    let parent = active_sandbox("sbx_progress");
    let mut current = ready_agent(&parent, "agt_progress");
    current.status = AgentStatus::Working;
    let turn = current.conversation.last_seq;
    current.conversation.active_turn = Some(turn);
    let generation = current.conversation.runtime_generation.unwrap();
    let progress = AgentLogKind::ToolOutputReported {
        call_id: "tool".into(),
        output: RecordedToolOutput {
            text: "progress".into(),
            truncated: false,
        },
    };
    let mut row = Document::new();
    let publish = |row: &mut Document, agent: &mut Agent| {
        let before = agent.clone();
        agent.revision += 1;
        agent.conversation.last_seq += 1;
        let mut fields = Document::new();
        record(
            row,
            &before,
            agent,
            std::slice::from_ref(&progress),
            &mut fields,
        );
        row.extend(fields);
    };
    publish(&mut row, &mut current);
    let mut next = current.clone();
    next.revision += 1;
    next.conversation.last_seq += 1;
    let sequence = next.conversation.last_seq;
    next.conversation.operation = Some(
        AgentOperationRecord::new(
            sequence,
            generation,
            turn,
            AgentOperationIntent::Interrupt,
            next.updated_at.clone(),
        )
        .unwrap(),
    );
    let mut request = request(&current, &parent, "stop");
    request.envelope.command = AgentCommand::Interrupt;
    request.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    request.response_id = None;
    request.queue_deadline = "2026-09-05T00:00:05Z".into();
    let mut command = request
        .record(1, current.conversation.last_seq, Some(turn))
        .unwrap();
    let receipt = command.receipt.clone();
    let mut lane = CommandLane {
        last_order: 1,
        ..Default::default()
    };
    assert!(lane
        .claim(
            &mut command,
            &CommandClaimRequest {
                agent_id: current.id.clone(),
                holder: "worker".into(),
                now: request.admitted_at.clone(),
                expires_at: "2026-09-05T00:00:30Z".into(),
            }
        )
        .unwrap());
    let original = AgentConversationMutation {
        settings_fence: None,
        command_claim: Some(command.work.lease.as_ref().unwrap().claim.clone()),
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: Some(SandboxMutationGuard::capture(&parent)),
        appended_at: next.updated_at.clone(),
        expected_agent_revision: current.revision,
        expected_last_seq: current.conversation.last_seq,
        runtime_generation: generation,
        agent: next,
        agent_logs: vec![AgentLogKind::OperationDeliveryChanged {
            operation_sequence: sequence,
            operation: AgentOperationKind::Interrupt,
            state: AgentOperationDelivery::DispatchFenced,
        }],
    };
    publish(&mut row, &mut current);
    assert_eq!(floor(&row, &current, turn), None);
    let assigned = sequence_interrupt(&row, &current, &original)
        .expect("a claimed Interrupt must follow proved tool progress on its original Turn");
    let operation = assigned.agent.conversation.operation.as_ref().unwrap();
    assert_eq!(operation.sequence, current.conversation.last_seq + 1);
    assert_eq!(operation.turn_sequence, turn);
    assert_eq!(assigned.command_claim, original.command_claim);
    assert_eq!(assigned.expected_agent_revision, current.revision);
    assert_eq!(assigned.expected_last_seq, current.conversation.last_seq);
    assert_eq!(assigned.appended_at, original.appended_at);
    assert!(sequence_interrupt(&row, &current, &assigned).is_none());

    let deadline = command.queue_deadline.clone();
    assert!(bind_command_dispatch(
        &mut command,
        &lane,
        &current,
        Some(turn),
        &assigned,
        &deadline
    )
    .is_err());
    assert!(command.work.dispatch.is_none());
    let dispatched = bind_command_dispatch(
        &mut command,
        &lane,
        &current,
        Some(turn),
        &assigned,
        &request.admitted_at,
    )
    .unwrap();
    assert_eq!(dispatched.turn_sequence, turn);
    assert_eq!(dispatched.operation_sequence, operation.sequence);
    assert!(bind_command_dispatch(
        &mut command,
        &lane,
        &current,
        Some(turn),
        &assigned,
        &request.admitted_at
    )
    .is_err());
    assert_eq!(command.work.dispatch, Some(dispatched));
    assert_eq!(command.queue_deadline, deadline);
    assert_eq!(command.receipt, receipt);

    let mut successor = current.clone();
    successor.conversation.active_turn = Some(turn + 1);
    assert!(sequence_interrupt(&row, &successor, &original).is_none());
    row.insert("agent_command_admission_fence", 1_i64);
    assert!(sequence_interrupt(&row, &current, &original).is_none());
}

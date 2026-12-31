use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
use layer2_core::sandbox::{
    agent_io::{bind_command_dispatch, AgentCommand, CommandClaimRequest, CommandLane},
    store::{AgentConversationMutation, SandboxMutationGuard},
    AgentOperationDelivery, AgentOperationIntent, AgentOperationKind, AgentOperationRecord,
    AgentStatus, AgentTurnUsage, AgentUsageCheckpoint, RecordedToolOutput,
};

fn usage(agent: &Agent, turn: u64, tokens: u64) -> (AgentUsageCheckpoint, AgentLogKind) {
    let checkpoint = AgentUsageCheckpoint {
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        source_turn: "source".into(),
        source_input: tokens,
        input_tokens: tokens,
        current_turn: Some(AgentTurnUsage {
            turn_sequence: turn,
            input_tokens: tokens,
            output_tokens: 0,
        }),
        ..Default::default()
    };
    let event = AgentLogKind::UsageUpdated {
        input_tokens: tokens,
        output_tokens: 0,
        context_used: checkpoint.context_used,
        context_window: checkpoint.context_window,
        turn_sequence: Some(turn),
        turn_input_tokens: tokens,
        turn_output_tokens: 0,
    };
    (checkpoint, event)
}

#[test]
fn withdrawal_opens_a_new_exact_presentation_interval_only_once() {
    let mut agent = ready_agent(&active_sandbox("sbx_boundary"), "agt_boundary");
    let mut row = doc! { "agent_command_admission_fence": 5_i64 };
    let idle = withdrawal_update(&row, &agent, false).unwrap();
    assert_eq!(
        idle,
        doc! { "$inc": { "agent_command_admission_fence": 1_i64 } }
    );
    agent.status = AgentStatus::Working;
    let turn = agent.conversation.last_seq;
    agent.conversation.active_turn = Some(turn);
    let stale = agent.revision;
    let fresh = withdrawal_update(&row, &agent, false).unwrap();
    let fields = fresh.get_document("$set").unwrap();
    agent.revision += 1;
    assert_eq!(fields.get_i64("revision").unwrap(), agent.revision as i64);
    assert_eq!(
        fields.get_i64("record.revision").unwrap(),
        agent.revision as i64
    );
    row.extend(fields.clone());
    row.insert("agent_command_admission_fence", 6_i64);
    assert_eq!(presentation_floor(&row, &agent, turn), Some(agent.revision));
    assert_eq!(presentation_floor(&row, &agent, turn + 1), None);
    let replay = withdrawal_update(&row, &agent, true).unwrap();
    assert_eq!(
        replay,
        doc! {
            "$inc": { "agent_command_admission_fence": 1_i64, PRESENTATION_FENCE: 1_i64 }
        }
    );
    let mut next = agent.clone();
    next.revision += 1;
    next.conversation.last_seq += 1;
    let (checkpoint, event) = usage(&agent, turn, 22);
    next.conversation.observations.usage = Some(checkpoint);
    let mut update = Document::new();
    record(&row, &agent, &next, &[event], &mut update);
    row.extend(update);
    let first = presentation_floor(&row, &next, turn).unwrap();
    assert_eq!(first, agent.revision);
    assert!(!(first..next.revision).contains(&stale));
    row.insert("agent_command_admission_fence", 7_i64);
    assert_eq!(presentation_floor(&row, &next, turn), None);
    assert_eq!(withdrawal_update(&row, &next, true).unwrap(), idle);
    row.insert("agent_command_admission_fence", i64::MAX);
    assert!(withdrawal_update(&row, &next, false).is_none());
}

#[test]
fn only_matching_same_turn_usage_advances_presentation() {
    let mut agent = ready_agent(&active_sandbox("sbx_counter"), "agt_counter");
    agent.status = AgentStatus::Working;
    let turn = agent.conversation.last_seq;
    agent.conversation.active_turn = Some(turn);
    let mut row = Document::new();
    let mut observed = agent.clone();
    observed.revision += 1;
    observed.conversation.last_seq += 1;
    observed.conversation.observations.usage = Some(usage(&agent, turn, 4).0);
    record(
        &Document::new(),
        &agent,
        &observed,
        &[usage(&agent, turn, 4).1],
        &mut row,
    );
    let advance = |row: &Document, next: &Agent, event: AgentLogKind| {
        let mut fields = Document::new();
        record(row, &observed, next, &[event], &mut fields);
        assert_eq!(floor(&fields, next, turn), None);
        let mut after = row.clone();
        after.extend(fields);
        presentation_floor(&after, next, turn).filter(|from| *from < next.revision)
    };
    let mut next = observed.clone();
    next.revision += 1;
    next.conversation.last_seq += 1;
    let (checkpoint, event) = usage(&agent, turn, 6);
    next.conversation.observations.usage = Some(checkpoint);
    assert_eq!(advance(&row, &next, event.clone()), Some(observed.revision));
    assert_eq!(advance(&row, &next, usage(&agent, turn, 7).1), None);
    let mut fenced = row.clone();
    fenced.insert("agent_command_admission_fence", 1_i64);
    assert_eq!(advance(&fenced, &next, event.clone()), None);
    let mut changed = next.clone();
    changed.conversation.runtime_generation = Some(2);
    assert_eq!(advance(&row, &changed, event.clone()), None);
    changed = next.clone();
    changed
        .conversation
        .observations
        .usage
        .as_mut()
        .unwrap()
        .conversation_id = "other".into();
    assert_eq!(advance(&row, &changed, event.clone()), None);
    changed = next.clone();
    changed.status = AgentStatus::WaitingApproval;
    assert_eq!(advance(&row, &changed, event), None);
    for (sequence, tokens) in [(turn + 1, 6), (turn, 3)] {
        let (checkpoint, event) = usage(&agent, sequence, tokens);
        next.conversation.observations.usage = Some(checkpoint);
        assert_eq!(advance(&row, &next, event), None);
    }
}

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
    let mut counters = current.clone();
    counters.revision += 1;
    counters.conversation.last_seq += 1;
    let (checkpoint, event) = usage(&current, turn, 9);
    counters.conversation.observations.usage = Some(checkpoint);
    let mut fields = Document::new();
    record(&row, &current, &counters, &[event], &mut fields);
    let mut counter_row = row.clone();
    counter_row.extend(fields);
    let after_usage = sequence_interrupt(&counter_row, &counters, &original)
        .expect("a claimed Interrupt must follow same-turn token updates");
    assert_eq!(
        after_usage.agent.conversation.observations,
        counters.conversation.observations
    );
    assert_eq!(
        after_usage.expected_last_seq,
        counters.conversation.last_seq
    );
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

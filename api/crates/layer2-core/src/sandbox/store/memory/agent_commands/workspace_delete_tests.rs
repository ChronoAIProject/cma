use super::super::agent_admission_tests::NOW;
use super::super::queued_cancellations_tests::{claim_request, queued};
use super::*;
use crate::ids::AgentResponseId;
use crate::sandbox::agent_io::{command_key_digest, AgentCommandWorkerStore};

fn another_command(
    source: &AdmittedAgentCommand,
    order: u64,
    status: AgentResponseStatus,
) -> AdmittedAgentCommand {
    let mut command = source.clone();
    command.receipt.envelope.command_id = AgentCommandId::generate();
    command.receipt.response_id = Some(AgentResponseId::generate());
    command.receipt.agent_order = order;
    command.key_sha256 = command_key_digest(&format!("delete-command-{order}")).unwrap();
    command.status = status;
    command.work.lease = None;
    command
}

#[tokio::test]
async fn workspace_delete_commands_require_the_exact_lease_and_cutoff() {
    let (store, mut agent, _, source) = queued().await;
    let claimed = store
        .claim_next_command(claim_request(&agent, "former-command-worker"))
        .await
        .unwrap()
        .unwrap();
    let claimed_id = &claimed.receipt.envelope.command_id;
    assert_eq!(claimed_id, &source.receipt.envelope.command_id);

    let lease = ActiveOpLease::successor(
        agent.operation_lease(),
        "workspace-delete".into(),
        MajorOpKind::DeleteAgent,
        "workspace-worker".into(),
        crate::seconds_from_rfc3339(NOW).unwrap() as i64 * 1000,
    )
    .unwrap();
    agent.status = AgentStatus::Deleting;
    agent.hydrate_operation_lease(Some(lease.clone()));

    let mut future = another_command(&source, 2, AgentResponseStatus::Queued);
    let cutoff = agent.conversation.last_seq;
    future.receipt.event_cursor = cutoff + 1;
    let future_id = future.receipt.envelope.command_id.clone();
    let completed = another_command(&source, 3, AgentResponseStatus::Completed);
    let completed_id = &completed.receipt.envelope.command_id;
    let mut foreign = another_command(&source, 1, AgentResponseStatus::Queued);
    foreign.receipt.envelope.agent_id = crate::AgentId("agt_other_workspace".into());
    let foreign_id = &foreign.receipt.envelope.command_id;

    let mut state = store.lock();
    state.domain.agents.insert(agent.id.clone(), agent.clone());
    state
        .agent_command_orders
        .get_mut(&agent.id)
        .unwrap()
        .last_order = 3;
    for command in [&future, &completed, &foreign] {
        state
            .agent_commands
            .insert(command.receipt.envelope.command_id.clone(), command.clone());
    }
    let original_commands = state.agent_commands.clone();
    let original_lane = state.agent_command_orders[&agent.id].clone();
    let successor = lease
        .take_over("replacement-worker".into(), lease.lease_until_ms)
        .unwrap();
    assert!(matches!(
        settle_workspace_delete_commands(&mut state, &agent, &successor, NOW),
        Err(SandboxStoreError::Conflict)
    ));
    let mut wrong_head = agent.clone();
    wrong_head.conversation.last_seq += 1;
    assert!(matches!(
        settle_workspace_delete_commands(&mut state, &wrong_head, &lease, NOW),
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert!(matches!(
        settle_workspace_delete_commands(&mut state, &agent, &lease, NOW),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(state.agent_commands, original_commands);
    assert_eq!(state.agent_command_orders[&agent.id], original_lane);

    state
        .agent_commands
        .get_mut(&future_id)
        .unwrap()
        .receipt
        .event_cursor = cutoff;
    settle_workspace_delete_commands(&mut state, &agent, &lease, NOW).unwrap();
    let settled = &state.agent_commands[claimed_id];
    assert_eq!(settled.status, AgentResponseStatus::Cancelled);
    assert_eq!(settled.receipt, claimed.receipt);
    assert_eq!(settled.revision, claimed.revision + 1);
    assert_eq!(settled.work.lease, None);
    assert_eq!(
        state.agent_commands[&future_id].status,
        AgentResponseStatus::Cancelled
    );
    assert_eq!(state.agent_commands[completed_id], completed);
    assert_eq!(state.agent_commands[foreign_id], foreign);
    let lane = &state.agent_command_orders[&agent.id];
    assert_eq!(lane.lease, None);
    assert_eq!(lane.last_order, original_lane.last_order);
    assert_eq!(lane.next_fence, original_lane.next_fence);
    let settled_commands = state.agent_commands.clone();
    settle_workspace_delete_commands(&mut state, &agent, &lease, NOW).unwrap();
    assert_eq!(state.agent_commands, settled_commands);
}

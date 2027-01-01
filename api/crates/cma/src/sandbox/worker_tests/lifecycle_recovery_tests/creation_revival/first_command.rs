use super::*;
use crate::sandbox::agent_worker_tests::first_message_contention_tests::command_worker_for_retained_startup;
use crate::sandbox::live_agents::LiveAgentTarget;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AdmissionReceipt, AgentCommand, AgentResponseStatus};
use layer2_core::sandbox::AgentOperationDelivery;
use mongodb::bson::{doc, Document};

const PROMPT: &str = "Inspect the restored project";

pub(super) async fn pending(fixture: &FencedNativeFixture, agent: &Agent) -> AdmissionReceipt {
    let commands = fixture.database().collection::<Document>("agent_commands");
    let filter = doc! { "agent_id": agent.id.as_str() };
    assert_eq!(commands.count_documents(filter.clone()).await.unwrap(), 1);
    let row = commands.find_one(filter).await.unwrap().unwrap();
    assert_eq!(row.get_str("status").unwrap(), "pending_startup");
    let id = AgentCommandId(row.get_str("_id").unwrap().to_owned());
    let original = fixture.store.get_command(&id).await.unwrap().unwrap();
    assert_eq!(original.receipt.envelope.agent_id, agent.id);
    assert_eq!(
        original.receipt.envelope.command,
        AgentCommand::message(PROMPT)
    );
    assert!(original.work.dispatch.is_none());
    original.receipt
}

pub(super) async fn dispatch(
    fixture: &FencedNativeFixture,
    retained: &super::retained_worker::RetainedWorker,
    sandbox: &Sandbox,
    workspace: &Workspace,
    admitted: &Agent,
    first: AdmissionReceipt,
) {
    let id = &first.envelope.command_id;
    let ready = fixture
        .store
        .get_agent(&admitted.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    let command = fixture.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(command.receipt, first);
    assert_eq!(command.status, AgentResponseStatus::Queued);
    assert!(command.work.dispatch.is_none());
    let target = LiveAgentTarget {
        agent_id: ready.id.clone(),
        conversation_id: ready.conversation.conversation_id.clone().unwrap(),
        runtime_generation: ready.conversation.runtime_generation.unwrap(),
    };
    let authority = retained
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    assert!(retained.registry.target_is_attached(&target));
    for holder in ["retained-first-command", "retained-replacement-command"] {
        let worker = command_worker_for_retained_startup(
            retained.store.clone(),
            retained.registry.clone(),
            sandbox,
            workspace,
            &ready,
            holder,
        );
        authority
            .run(worker.run_scheduled(id))
            .await
            .unwrap()
            .unwrap();
    }
    let command = fixture.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(command.receipt, first);
    assert_eq!(command.status, AgentResponseStatus::InProgress);
    assert!(command.work.lease.is_none());
    let dispatch = command.work.dispatch.unwrap();
    assert_eq!(dispatch.claim.fence, 1);
    assert_eq!(dispatch.delivery, AgentOperationDelivery::DispatchFenced);
    assert_eq!(dispatch.runtime_generation, target.runtime_generation);
    let observation = command.work.observation.unwrap();
    assert_eq!(observation.delivery, AgentOperationDelivery::WriteConfirmed);
    let working = fixture
        .store
        .get_agent(&admitted.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        working.conversation.active_turn,
        Some(dispatch.turn_sequence)
    );
    assert_eq!(
        working.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::WriteConfirmed
    );
    assert_eq!(observation.event_cursor, working.conversation.last_seq);
    let prompts = fixture.runtime_observations().prompt_acceptances();
    let slot = layer3_adapter::AgentSlot::new(admitted.id.as_str());
    let observed: Vec<_> = prompts
        .iter()
        .filter(|prompt| prompt.slot == slot)
        .collect();
    let [prompt] = observed.as_slice() else {
        panic!(
            "expected exactly one accepted first prompt, got {}",
            observed.len()
        );
    };
    assert_eq!(
        prompt.prompt_id,
        layer3_adapter::PromptIdentity::new(
            &target.conversation_id,
            target.runtime_generation,
            dispatch.turn_sequence,
        )
    );
    assert!(
        matches!(prompt.content.as_slice(), [layer3_adapter::ContentBlock::Text(text)] if text.text == PROMPT)
    );
    let commands = fixture.database().collection::<Document>("agent_commands");
    assert_eq!(
        commands
            .count_documents(doc! {"agent_id": admitted.id.as_str()})
            .await
            .unwrap(),
        1
    );
}

use super::*;
use crate::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentDeleteRequest, AgentStopRequest,
};

fn assert_winner(store: &InMemorySandboxStore, agent: &Agent) -> MemoryStartupInterruption {
    let expected = agent.operation_lease().unwrap();
    let state = store.lock();
    let startup = &state.agent_startup[&agent.id];
    assert!(startup.lease.is_none());
    let interruption = startup
        .first_command
        .as_ref()
        .unwrap()
        .interruption
        .as_ref()
        .unwrap();
    assert_eq!(interruption.operation_id, expected.op_id);
    assert_eq!(interruption.fence, expected.op_fence);
    assert_eq!(interruption.kind, expected.op_kind);
    assert_eq!(interruption.cutoff_seq, agent.conversation.last_seq);
    interruption.clone()
}

pub(super) async fn assert_stop_retry(store: &InMemorySandboxStore, request: AgentStopRequest) {
    let AgentControlResult::Scheduled(stopping) =
        store.schedule_agent_stop(request.clone()).await.unwrap()
    else {
        panic!("Stop must schedule a new operation");
    };
    let interruption = assert_winner(store, &stopping);
    assert_eq!(interruption.kind, MajorOpKind::StopAgent);
    assert_eq!(
        store.schedule_agent_stop(request).await.unwrap(),
        AgentControlResult::Existing(stopping.clone())
    );
    assert_eq!(assert_winner(store, &stopping), interruption);
}

#[tokio::test]
async fn delete_retains_first_command_interruption_on_retry() {
    use crate::sandbox::FirstMessageRecord;

    let store = super::super::agent_admission_tests::ready_store(2).await;
    bind_fixture_runtime(store.lock().domain.sandboxes.values_mut().next().unwrap());
    let mut admission = super::super::agent_admission_tests::admission("delete-before-ready");
    admission.event_at = crate::rfc3339_at(std::time::SystemTime::now());
    admission.created_by = Some(ResourceActor::Api {
        subject: admission.owner.clone(),
        delegation_id: None,
    });
    admission.first_message = Some(
        FirstMessageRecord::new(
            admission.creation_key.clone(),
            "Retain the original command.",
            admission.event_at.clone(),
        )
        .unwrap(),
    );
    let created = store.admit_agent(admission.clone()).await.unwrap();
    let agent = &created.creation().agent;
    let original = store.lock().agent_startup[&agent.id]
        .first_command
        .as_ref()
        .unwrap()
        .record
        .clone();
    let request = AgentDeleteRequest {
        target: agent.into(),
        requested_at: admission.event_at.clone(),
    };
    let AgentControlResult::Scheduled(deleting) =
        store.schedule_agent_delete(request.clone()).await.unwrap()
    else {
        panic!("Delete must schedule a new operation");
    };
    let interruption = assert_winner(&store, &deleting);
    assert_eq!(interruption.kind, MajorOpKind::DeleteAgent);
    assert_eq!(
        store.schedule_agent_delete(request).await.unwrap(),
        AgentControlResult::Existing(deleting.clone())
    );
    assert_eq!(assert_winner(&store, &deleting), interruption);
    let cancelled = store
        .get_admitted_command(&original.scope(), &original.key_sha256)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.status, AgentResponseStatus::Cancelled);
    assert_eq!(cancelled.receipt, original.receipt);
}

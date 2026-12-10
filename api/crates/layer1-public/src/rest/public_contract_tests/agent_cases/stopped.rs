use std::sync::Arc;
use std::time::Duration;

use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentControlTarget, AgentLogStore, AgentStopRequest,
    AgentStore, InMemorySandboxStore, SandboxEventStore,
};
use layer2_core::sandbox::{
    AgentLogKind, AgentOperationDelivery, AgentStatus, AgentStopReason, SandboxEventKind,
};
use layer2_core::AgentId;

pub(super) async fn after_acknowledgement(
    store: Arc<InMemorySandboxStore>,
    id: AgentId,
    reason: AgentStopReason,
) {
    let agent = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let agent = store.get_agent(&id).await.unwrap().unwrap();
            if agent
                .conversation
                .operation
                .as_ref()
                .is_some_and(|operation| operation.state == AgentOperationDelivery::WriteConfirmed)
            {
                break agent;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("runtime dispatch must acknowledge before stop scheduling");
    let admitted = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: reason.clone(),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();

    let AgentControlResult::Scheduled(mut stopping) = admitted else {
        panic!("the acknowledged turn must admit one stop");
    };
    assert_eq!(stopping.status, AgentStatus::Stopping);
    assert_eq!(stopping.requested_stop_reason.as_ref(), Some(&reason));

    // The public stream observes settlement. Physical Stop proof is exercised at the worker boundary.
    let at = layer2_core::now_rfc3339();
    let revision = stopping.revision;
    let sandbox_id = stopping.sandbox_id.clone();
    stopping
        .transition(AgentStatus::Stopped, at.clone(), Some(reason.clone()))
        .unwrap();
    let event = store
        .append_agent_log(
            &id,
            at.clone(),
            AgentLogKind::Stopped {
                reason: reason.as_str().into(),
            },
        )
        .await
        .unwrap();
    stopping.conversation.last_seq = event.seq;
    store.save_agent(revision, stopping).await.unwrap();
    store
        .append_sandbox_event(
            &sandbox_id,
            at,
            SandboxEventKind::AgentStatusChanged {
                agent_id: id,
                from: AgentStatus::Stopping,
                to: AgentStatus::Stopped,
            },
        )
        .await
        .unwrap();
}

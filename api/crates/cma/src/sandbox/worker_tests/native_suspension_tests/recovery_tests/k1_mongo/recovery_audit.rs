use super::*;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxEventStore;
use layer2_core::{sandbox::SandboxEvent, AgentId};

pub(super) async fn assert_loss(
    replica: &MongoSandboxStore,
    sandbox_id: &SandboxId,
    persisted: &Document,
    expected_interruption: &layer2_core::sandbox::SandboxInterruption,
    before_events: &[SandboxEvent],
) -> Vec<SandboxEvent> {
    assert_eq!(
        persisted
            .get_document("record")
            .unwrap()
            .get_document("lifecycle")
            .unwrap()
            .get_document("interruption")
            .unwrap(),
        &mongodb::bson::serialize_to_document(expected_interruption).unwrap()
    );
    let loss_events = replica.sandbox_events(sandbox_id, 0, 200).await.unwrap();
    assert_eq!(&loss_events[..before_events.len()], before_events);
    let loss_event = loss_events.last().unwrap();
    assert_eq!(
        loss_event.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Reviving,
        }
    );
    assert_eq!(loss_event.appended_at, expected_interruption.detected_at);
    assert_eq!(
        loss_events[before_events.len()..]
            .iter()
            .filter(|event| event.kind == loss_event.kind)
            .count(),
        1
    );
    loss_events
}

pub(super) async fn assert_completion(
    database: &mongodb::Database,
    replica: &MongoSandboxStore,
    resumed: &Sandbox,
    original_lease: &ActiveOpLease,
    loss_events: &[SandboxEvent],
    agent_id: &AgentId,
) {
    let settled = resumed.operation_lease().unwrap();
    assert_eq!(settled.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(
        settled.originating_fence(),
        original_lease.originating_fence()
    );
    assert_eq!(settled.deadline_at_ms, original_lease.deadline_at_ms);
    assert!(resumed.in_flight_operation().is_none());
    assert_eq!(
        replica.get_sandbox(&resumed.id).await.unwrap(),
        Some(resumed.clone())
    );
    let terminal = database
        .collection::<Document>("sandboxes")
        .find_one(doc! { "_id": resumed.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal.get_document("op_lease").unwrap(),
        &mongodb::bson::serialize_to_document(settled).unwrap()
    );
    assert_eq!(terminal.get_str("op_committed_phase").unwrap(), "executing");
    let receipt = terminal.get_document("op_terminal_result").unwrap();
    assert_eq!(
        receipt.get_i64("op_fence").unwrap(),
        i64::try_from(settled.op_fence).unwrap()
    );
    let digest = receipt.get_str("sha256").unwrap();
    assert_eq!(digest.len(), 64);
    assert!(digest
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));
    let final_events = replica.sandbox_events(&resumed.id, 0, 200).await.unwrap();
    assert_eq!(&final_events[..loss_events.len()], loss_events);
    let completion = &final_events[loss_events.len()..];
    assert_eq!(
        completion
            .iter()
            .map(|event| &event.kind)
            .collect::<Vec<_>>(),
        vec![
            &SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Active
            },
            &SandboxEventKind::Revived,
            &SandboxEventKind::AgentStatusChanged {
                agent_id: agent_id.clone(),
                from: AgentStatus::Paused,
                to: AgentStatus::Ready
            },
        ]
    );
    assert!(completion
        .iter()
        .all(|event| event.appended_at == resumed.runtime.as_ref().unwrap().bound_at));
    assert!(completion[0].appended_at >= loss_events.last().unwrap().appended_at);
}

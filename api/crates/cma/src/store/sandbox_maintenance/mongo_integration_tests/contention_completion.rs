//! Complete the admitted inactivity Pause with a fixture suspension receipt.
use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;

pub(super) async fn complete(store: &MongoSandboxStore, id: &SandboxId) {
    let pausing = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    let context = store
        .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context.lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(context.lease.phase, OpExecPhase::Executing);
    assert_eq!(pausing.operation_lease(), Some(&context.lease));
    let agent = store
        .get_agent(&AgentId(format!("agt_{id}")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.status, AgentStatus::Paused);
    let before = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        before
            .iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Ready,
                    to: AgentStatus::Paused
                }
            ))
            .count(),
        1
    );
    let runtime = pausing.runtime.as_ref().unwrap();
    let recovery = pausing.retained_home_recovery().unwrap();
    let proof = layer2_core::profiles::content_digest(&(runtime, &recovery.home_identity)).unwrap();
    let at = layer2_core::now_rfc3339();
    assert!(matches!(
        store
            .publish_retained_pause(&context, &proof, |current| {
                assert_eq!(current, &pausing);
                let mut paused = current.clone();
                paused.lifecycle.suspended_runtime = paused.runtime.take().map(Box::new);
                assert_eq!(paused.operation_lease(), Some(&context.lease));
                paused
                    .transition(SandboxStatus::Paused, at, None)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                paused
                    .validate()
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                Ok(paused)
            })
            .await
            .unwrap(),
        Confirmed::Applied(())
    ));
    assert!(matches!(
        store
            .publish_retained_pause(&context, &proof, |_| panic!("Pause receipt must replay"))
            .await
            .unwrap(),
        Confirmed::Replayed(())
    ));
    let paused = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.in_flight_operation().is_none());
    assert_eq!(paused.operation_lease(), Some(&context.lease));
    assert!(paused.runtime.is_none() && paused.work.lease.is_none());
    assert_eq!(paused.lifecycle.home, pausing.lifecycle.home);
    assert_eq!(paused.lifecycle.suspended_runtime.as_deref(), Some(runtime));
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), before);
    let events = store.sandbox_events(id, 0, 100).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Pausing,
                    to: SandboxStatus::Paused
                }
            ))
            .count(),
        1
    );
}

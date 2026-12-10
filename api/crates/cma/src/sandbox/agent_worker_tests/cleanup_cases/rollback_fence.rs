use super::super::cleanup_scheduling_tests::ScopedDeleteFixture;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::AgentStore, Agent, AgentRestartControl, AgentRestartService,
    AgentStatus,
};
use layer2_core::Caller;
use mongodb::{bson::Document, Database};

pub(super) async fn assert_settled_fence(
    database: &Database,
    rolling_back: &Agent,
    rollback_lease: &ActiveOpLease,
    row: &Document,
) {
    let finality = row.get_document("agent_restart_rollback_finality").unwrap();
    let authority = finality
        .get_document("reservation")
        .unwrap()
        .get_i64("authority_fence")
        .unwrap();
    assert_eq!(
        row.get_document("op_lease")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        authority
    );
    assert_eq!(
        row.get_document("agent_settled_operation")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        authority
    );
    let reopened = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let retained = reopened.get_agent(&rolling_back.id).await.unwrap().unwrap();
    assert_eq!(
        retained.operation_fence(),
        u64::try_from(authority).unwrap()
    );
    assert!(retained.operation_lease().is_none());
    let receipt: DurableAgentControlReceipt =
        mongodb::bson::deserialize_from_bson(finality.get("receipt").unwrap().clone()).unwrap();
    assert_eq!(
        reopened
            .finish_scoped_restart_rollback(
                rolling_back,
                rollback_lease,
                &receipt,
                &layer2_core::now_rfc3339(),
            )
            .await
            .unwrap(),
        TransitionOutcome::StaleFence,
    );
}

pub(super) async fn assert_subsequent_restart(
    fixture: &ScopedDeleteFixture,
    service: &AgentRestartService,
    caller: &Caller,
    stopped: &Agent,
    rollback_lease: &ActiveOpLease,
) {
    let accepted = service
        .restart(caller, &stopped.id, "restart-after-timeout")
        .await
        .unwrap();
    let source = accepted.source.as_ref().unwrap();
    assert_eq!(accepted.predecessor_stop_operation, rollback_lease.op_id);
    assert_eq!(source.stop.operation_id, rollback_lease.op_id);
    assert_eq!(
        source.stop.originating_fence,
        rollback_lease.originating_fence()
    );
    assert_eq!(Some(&source.stop.completed_at), stopped.stopped_at.as_ref());
    assert_eq!(
        Some(&source.conversation_id),
        stopped.conversation.conversation_id.as_ref()
    );
    assert_eq!(
        Some(accepted.next_incarnation),
        stopped
            .conversation
            .runtime_generation
            .and_then(|previous| previous.checked_add(1)),
    );
    let successor = fixture.lease(&stopped.id).await;
    assert_eq!(successor.op_id, accepted.operation_id);
    assert!(successor.op_fence > stopped.operation_fence());
    let candidate = fixture.candidate(&stopped.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let recovered = fixture.harness.stored(&stopped.id).await;
    assert_eq!(recovered.status, AgentStatus::Ready);
    assert_eq!(
        recovered.conversation.conversation_id,
        stopped.conversation.conversation_id
    );
    assert_eq!(
        recovered.conversation.runtime_generation,
        Some(accepted.next_incarnation)
    );
    let row = fixture.row(&stopped.id).await;
    assert!(row.contains_key("agent_restart_finality"));
    assert!(!row.contains_key("agent_restart_rollback_finality"));
    assert_eq!(
        service
            .restart(caller, &stopped.id, "restart-after-timeout")
            .await
            .unwrap(),
        accepted,
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    assert_eq!(fixture.harness.stored(&stopped.id).await, recovered);
}

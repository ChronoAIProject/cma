use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::AgentStore, Agent};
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

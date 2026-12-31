use super::*;

impl InlineAgentLifecycle {
    pub(crate) fn resume_pending(self: &Arc<Self>) {
        self.resume_pending_with_sign_ins(tokio::sync::mpsc::channel(1).1);
    }
}

pub(crate) async fn settle_connected_fixture(
    operations: &MongoAgentLifecycleStore,
    database: &mongodb::Database,
    id: &str,
) {
    use layer2_core::sandbox::{FixedSandboxCredentialPrerequisite, SandboxCredentialPrerequisite};
    use mongodb::bson::{doc, DateTime, Document};

    assert!(operations.claim(id).await.unwrap().is_none());
    let owner = SubjectId::new("owner");
    let services = [layer2_core::ServiceId::new("fixture-service")];
    assert!(FixedSandboxCredentialPrerequisite::SetupRequired
        .check_services(&owner, &services)
        .await
        .is_err());
    let rows = database.collection::<Document>("agent_lifecycle_operations");
    assert_eq!(
        rows.update_one(
            doc! { "_id": id, "status": "waiting_for_connection" },
            doc! { "$set": { "retry_at": DateTime::from_millis(0) } },
        )
        .await
        .unwrap()
        .matched_count,
        1
    );
    let claimed = operations.claim_connection_wait(id).await.unwrap().unwrap();
    assert_eq!(claimed.sandbox_id.as_deref(), Some("sbx_replay_fixture"));
    assert!(claimed.connection.is_none());
    assert!(operations
        .claim_connection_wait(id)
        .await
        .unwrap()
        .is_none());
    FixedSandboxCredentialPrerequisite::Ready
        .check_services(&owner, &services)
        .await
        .unwrap();
    operations
        .succeed(&claimed.lease().unwrap(), "fixture-agent")
        .await
        .unwrap();
}

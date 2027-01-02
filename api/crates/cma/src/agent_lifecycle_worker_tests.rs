use super::*;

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

impl InlineAgentLifecycle {
    pub(crate) fn resume_pending(self: &Arc<Self>) {
        self.resume_pending_with_sign_ins(tokio::sync::mpsc::channel(1).1);
    }

    pub(in crate::agent_lifecycle) async fn resume_fixture_worker(
        &self,
        owner: &SubjectId,
        pending_id: &str,
    ) -> crate::store::LifecycleRecord {
        let progress = async {
            loop {
                let row = self
                    .operations
                    .read_for_owner(owner, pending_id)
                    .await
                    .unwrap()
                    .unwrap();
                if row.agent_id.is_some() {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            result = self.recheck_connection(pending_id) => panic!("worker exited before binding its Agent: {result:?}"),
            row = tokio::time::timeout(Duration::from_secs(10), progress) => row.unwrap(),
        }
    }
}

#[test]
fn only_a_named_creation_loses_its_title_to_cleanup() {
    use layer1_public::rest::AgentLifecycleTitleMode;
    use layer2_core::sandbox::AgentServiceError;
    let mut request: AgentLifecycleCreateRequest =
        serde_json::from_value(json!({"name":"★"})).unwrap();
    assert!(validation::creation_name_error(&request).is_some());
    request.title_mode = Some(AgentLifecycleTitleMode::Named);
    assert!(validation::creation_name_error(&request).is_some());
    request.title_mode = Some(AgentLifecycleTitleMode::Automatic);
    assert_eq!(validation::creation_name_error(&request), None);
    for error in [
        AgentServiceError::Unavailable("storage outage".into()),
        AgentServiceError::Corrupt("agent title is not canonical".into()),
    ] {
        assert!(matches!(
            agent_error(error),
            AgentLifecycleProvisioningError::Unavailable
        ));
    }
}

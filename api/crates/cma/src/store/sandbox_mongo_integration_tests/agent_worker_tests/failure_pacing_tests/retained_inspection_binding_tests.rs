use super::retained_park_regression_tests::{on_test_thread, Owner, Retained};
use super::*;
use crate::store::agent_failure_pacing::ConnectionRetryAdmission;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;

async fn admit(
    owner: &Owner,
    candidate: &AgentConnectionRecoveryCandidate,
) -> Result<ConnectionRetryAdmission, SandboxStoreError> {
    let store = Arc::clone(&owner.store);
    let candidate = candidate.clone();
    on_production_worker(format!("{} admit", owner.selector), move || async move {
        Box::pin(store.admit_connection_retry(&candidate, SystemTime::now())).await
    })
    .await
}

#[test]
#[ignore = "requires a disposable MongoDB replica set"]
fn existing_retained_park_refuses_a_missing_sandbox_runtime_binding() {
    on_test_thread(|| async {
        let fixture = Retained::start(
            "existing_retained_park_refuses_a_missing_sandbox_runtime_binding",
            "auth",
        )
        .await;
        let agent = &fixture.agent;
        let owner = fixture.owner(&fixture.client, "first").await;
        assert_eq!(owner.reconnect(agent).await.unwrap(), 0);
        let park = fixture
            .park()
            .await
            .expect("the receiver refusal wrote a park");
        let counts = fixture.runtime.receiver_counts();

        let filter = doc! {"_id": agent.sandbox_id.as_str()};
        let rows = &owner.store.sandboxes;
        let original = rows.find_one(filter.clone()).await.unwrap().unwrap();
        let mut sandbox = read_sandbox(&original).unwrap();
        let runtime_id = sandbox.runtime.take().unwrap().runtime_id;
        let fields = sandbox_replacement_fields(&sandbox).unwrap();
        let changed = rows
            .update_one(filter.clone(), doc! {"$set": fields})
            .await
            .unwrap();
        assert_eq!(changed.matched_count, 1);
        let unbound = rows.find_one(filter.clone()).await.unwrap().unwrap();
        assert_eq!(read_sandbox(&unbound).unwrap(), sandbox);

        let candidate = AgentConnectionRecoveryCandidate::from_agent(agent).unwrap();
        assert!(matches!(
            admit(&owner, &candidate).await,
            Err(SandboxStoreError::Corrupt(reason))
                if reason.contains("existing retained inspection park")
        ));
        assert_eq!(fixture.park().await, Some(park.clone()));
        assert_eq!(fixture.runtime.receiver_counts(), counts);

        fixture.replace_park(None).await;
        assert!(matches!(
            admit(&owner, &candidate).await.unwrap(),
            ConnectionRetryAdmission::Due(observation) if observation.inspected_runtime().is_none()
        ));

        rows.replace_one(filter, original).await.unwrap();
        fixture.replace_park(Some(&park)).await;
        assert!(matches!(
            admit(&owner, &candidate).await.unwrap(),
            ConnectionRetryAdmission::Due(observation)
                if observation.inspected_runtime() == Some(runtime_id.as_str())
        ));
        fixture.client.database(&fixture.name).drop().await.unwrap();
    });
}

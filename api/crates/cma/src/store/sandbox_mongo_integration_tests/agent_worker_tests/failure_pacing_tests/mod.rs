//! Real persistence/claim/publication contracts, with a deterministic logical clock.
use super::*;
use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
use std::time::{Duration, SystemTime};

mod admission_tests;
mod cleanup_discovery_tests;
mod helpers;
mod ownership_retry_compatibility_tests;
mod ownership_retry_discovery_tests;
mod ownership_retry_wake_tests;
mod ownership_retry_worker_tests;
mod ownership_tests;
mod wake_tests;
mod worker_tests;
use helpers::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_survives_restart_and_reduces_complete_scans() {
    crate::store::agent_log_telemetry::isolated_test(async {
        let (client, name) = database("failure_pacing_counts").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let agent = idle_connection_fixture(&store, "paced", AgentStatus::Ready).await;
        let history = store.agent_log(&agent.id, 0, 20).await.unwrap();
        let ordinary = idle_connection_fixture(&store, "ordinary", AgentStatus::Ready).await;
        let (mut store, coordinator) = manager(&store, "retained-retry").await;
        let authority = acquire_retry_authority(&coordinator, &agent).await;
        let before = scans();
        let mut attempts = Vec::new();
        for seconds in (0..=3600).step_by(30) {
            if seconds == 60 {
                store = Arc::new(
                    MongoSandboxStore::open(&client, &name)
                        .await
                        .unwrap()
                        .enable_agent_ownership("retained-retry".into())
                        .await
                        .unwrap(),
                );
            }
            match authority
                .run(connection_retry_admission(&store, &agent.id, seconds))
                .await
                .unwrap()
            {
                ConnectionRetryAdmission::Due(observed) => {
                    assert!(authority
                        .run(record(&store, &observed, seconds, REFUSAL))
                        .await
                        .unwrap());
                    attempts.push(seconds);
                }
                ConnectionRetryAdmission::Held => {}
                ConnectionRetryAdmission::Superseded => {
                    panic!("unchanged Agent must remain eligible")
                }
            }
        }
        assert_eq!(&attempts[..5], &[0, 30, 90, 210, 450]);
        assert!(attempts.windows(2).all(|pair| pair[1] - pair[0] <= 300));
        assert_eq!(attempts.len(), 15);
        assert_eq!(
            mongodb::bson::deserialize_from_bson::<u32>(
                marker(&store, &agent.id)
                    .await
                    .get("attempts")
                    .unwrap()
                    .clone()
            )
            .unwrap(),
            15
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(store.agent_log(&agent.id, 0, 20).await.unwrap(), history);

        let mut ordinary_attempts = 0;
        for seconds in (0..=3600).step_by(30) {
            // An inspection with no definite refusal cannot install a durable hold.
            let _ = observation(&store, &ordinary.id, seconds).await;
            ordinary_attempts += 1;
        }
        assert_eq!(ordinary_attempts, 121);
        assert_eq!(
            scans() - before,
            0,
            "eventless retries and unobserved admissions must not scan Agent history"
        );
        assert_eq!(store.get_agent(&ordinary.id).await.unwrap(), Some(ordinary));
        client.database(&name).drop().await.unwrap();
    })
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_does_not_starve_first_work_or_expired_fallback() {
    let (client, name) = database("failure_pacing_fairness").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let held = idle_connection_fixture(&store, "a_held", AgentStatus::Ready).await;
    let fresh = idle_connection_fixture(&store, "z_fresh", AgentStatus::Ready).await;
    let (retry_store, coordinator) = manager(&store, "retained-retry").await;
    let authority = acquire_retry_authority(&coordinator, &held).await;
    for second in [0, 30, 90, 210, 450] {
        fail(&retry_store, &authority, second, REFUSAL).await;
    }
    assert!(held.id < fresh.id);
    assert_held_prefix(&store, &held, &fresh, "failure-pacing", 451).await;
    // A held prefix cannot starve a later inspection. Its maximum hold expires
    // on the durable clock even after reopening the store.
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert!(matches!(
        connection_retry_admission(&reopened, &held.id, 749).await,
        ConnectionRetryAdmission::Held
    ));
    assert!(matches!(
        connection_retry_admission(&reopened, &held.id, 750).await,
        ConnectionRetryAdmission::Due(_)
    ));
    assert_eq!(reopened.get_agent(&held.id).await.unwrap(), Some(held));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_class_change_and_missing_hint_keep_ordinary_retries() {
    let (client, name) = database("failure_pacing_classes").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "classes", AgentStatus::Ready).await;
    let (store, coordinator) = manager(&store, "retained-retry").await;
    let authority = acquire_retry_authority(&coordinator, &agent).await;
    fail(&store, &authority, 0, REFUSAL).await;
    fail(&store, &authority, 30, REFUSAL).await;
    fail(
        &store,
        &authority,
        90,
        ConnectionRetryRefusal::ParentNotReady,
    )
    .await;
    assert_eq!(until(&store, &agent.id).await, stamp(120));
    fail(&store, &authority, 120, REFUSAL).await;
    assert_eq!(until(&store, &agent.id).await, stamp(150));
    fail(&store, &authority, 150, REFUSAL).await;
    assert_eq!(until(&store, &agent.id).await, stamp(210));
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$unset": {RETRY_FIELD: ""}},
        )
        .await
        .unwrap();
    let observed = owned_observation(&store, &authority, 180).await;
    assert!(record(&store, &observed, 180, REFUSAL).await);
    assert!(
        !record(&store, &observed, 180, REFUSAL).await,
        "stale observation cannot record duplicate refusal"
    );
    let exact = owned_observation(&store, &authority, 210).await;
    assert!(!authority
        .run(store.clear_connection_retry(&observed))
        .await
        .unwrap()
        .unwrap());
    assert!(authority
        .run(store.clear_connection_retry(&exact))
        .await
        .unwrap()
        .unwrap());
    assert!(matches!(
        connection_retry_admission(&store, &agent.id, 210).await,
        ConnectionRetryAdmission::Due(_)
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    client.database(&name).drop().await.unwrap();
}

//! Real command admission does not change the aggregate revision. Its durable
//! generation must still wake inspection before either retry deadline.
use super::*;
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
use layer2_core::sandbox::agent_io::{
    AgentCommandStore, CommandLedgerError, CommandReservation, CommandReservationResult,
};

async fn admit_command(
    store: &MongoSandboxStore,
    id: &AgentId,
    seconds: u64,
) -> CommandReservation {
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut reservation = request(&agent, &parent, "pacing-wake");
    reservation.admitted_at = stamp(seconds);
    reservation.queue_deadline = stamp(seconds + 600);
    assert!(matches!(
        store.reserve_command(reservation.clone()).await.unwrap(),
        CommandReservationResult::Created(_)
    ));
    // Prove this is normal admission, with no synthetic revision change.
    assert_eq!(store.get_agent(id).await.unwrap(), Some(agent));
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    reservation
}

async fn establish_hold(store: &MongoSandboxStore, authority: &Arc<Authority>) {
    for seconds in [0, 30, 90, 210, 450] {
        fail(store, authority, seconds, REFUSAL).await;
    }
    assert_eq!(until(store, &authority.token.agent_id).await, stamp(750));
    assert!(matches!(
        helpers::connection_retry_admission(store, &authority.token.agent_id, 451).await,
        ConnectionRetryAdmission::Held
    ));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_new_command_wakes_maximum_hold_and_resets_after_restart() {
    let (client, name) = database("failure_pacing_admission").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "admission", AgentStatus::Ready).await;
    let (retry_store, coordinator) = manager(&store, "retained-retry").await;
    let authority = acquire_retry_authority(&coordinator, &agent).await;
    establish_hold(&retry_store, &authority).await;
    let reservation = admit_command(&store, &agent.id, 451).await;
    drop(retry_store);
    drop(store);
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert!(matches!(
        helpers::connection_retry_admission(&reopened, &agent.id, 451).await,
        ConnectionRetryAdmission::Due(_)
    ));
    assert_eq!(
        reopened
            .agent_command_admission_generation(&agent.id)
            .await
            .unwrap(),
        Some(1)
    );
    let retry_store = reopened
        .clone()
        .enable_agent_ownership("retained-retry".into())
        .await
        .unwrap();
    fail(&retry_store, &authority, 451, REFUSAL).await;
    assert_eq!(until(&reopened, &agent.id).await, stamp(481));
    // Idempotent replay is not new work and cannot continually defeat pacing.
    assert!(matches!(
        reopened.reserve_command(reservation).await.unwrap(),
        CommandReservationResult::Existing(_)
    ));
    let current = reopened.get_agent(&agent.id).await.unwrap().unwrap();
    let parent = reopened
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut refused = request(&current, &parent, "full-queue");
    refused.queue_capacity = 1;
    assert_eq!(
        reopened.reserve_command(refused).await,
        Err(CommandLedgerError::QueueFull)
    );
    assert_eq!(
        reopened
            .agent_command_admission_generation(&agent.id)
            .await
            .unwrap(),
        Some(1)
    );
    assert!(matches!(
        helpers::connection_retry_admission(&reopened, &agent.id, 452).await,
        ConnectionRetryAdmission::Held
    ));
    assert_eq!(
        reopened
            .agent_commands
            .count_documents(doc! {"status": "queued"})
            .await
            .unwrap(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failure_pacing_admission_racing_publication_cannot_reinstall_old_hold() {
    let (client, name) = database("failure_pacing_admission_race").await;
    for before_publication in [true, false] {
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let agent = idle_connection_fixture(&store, "admission_race", AgentStatus::Ready).await;
        let (retry_store, coordinator) = manager(&store, "retained-retry").await;
        let authority = acquire_retry_authority(&coordinator, &agent).await;
        establish_hold(&retry_store, &authority).await;
        let observed = owned_observation(&retry_store, &authority, 750).await;
        let reservation = if before_publication {
            let reservation = admit_command(&store, &agent.id, 750).await;
            assert!(!record(&retry_store, &observed, 750, REFUSAL).await);
            reservation
        } else {
            assert!(record(&retry_store, &observed, 750, REFUSAL).await);
            admit_command(&store, &agent.id, 750).await
        };
        let command_filter = doc! {"_id": reservation.envelope.command_id.as_str()};
        let command = store
            .agent_commands
            .find_one(command_filter.clone())
            .await
            .unwrap()
            .unwrap();
        let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
        assert!(!record(&retry_store, &observed, 750, REFUSAL).await);
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        let reopened_retry = reopened
            .clone()
            .enable_agent_ownership("retained-retry".into())
            .await
            .unwrap();
        fail(&reopened_retry, &authority, 751, REFUSAL).await;
        assert_eq!(until(&reopened, &agent.id).await, stamp(781));
        assert_eq!(
            reopened
                .agent_commands
                .find_one(command_filter)
                .await
                .unwrap(),
            Some(command)
        );
        assert_eq!(
            reopened.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            reopened.agent_log(&agent.id, 0, 100).await.unwrap(),
            history
        );
        assert!(reopened
            .agent_log(&agent.id, agent.conversation.last_seq, 10)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            reopened
                .agent_commands
                .count_documents(doc! {"status": "queued"})
                .await
                .unwrap(),
            1
        );
        client.database(&name).drop().await.unwrap();
    }
}

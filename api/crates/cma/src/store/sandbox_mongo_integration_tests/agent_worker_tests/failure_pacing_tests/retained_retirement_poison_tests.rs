use super::retained_park_regression_tests::{on_test_thread, Retained, REMOVAL_CLIENT};
use super::*;
use crate::store::agent_inspection_park::recovery::consume;
use mongodb::options::ClientOptions;
use tokio::sync::broadcast::error::TryRecvError;

#[test]
#[ignore = "requires a disposable MongoDB replica set"]
fn poisoned_retirement_state_blocks_an_attached_consumed_park() {
    on_test_thread(|| async {
        let fixture = Retained::start(
            "poisoned_retirement_state_blocks_an_attached_consumed_park",
            "auth",
        )
        .await;
        let agent = &fixture.agent;
        let first = fixture.owner(&fixture.client, "first").await;
        assert_eq!(first.reconnect(agent).await.unwrap(), 0);
        let parked = fixture.park().await.expect("receiver refusal wrote a park");
        let park_id = parked.get_str("id").unwrap();
        first.release(agent).await;
        assert!(consume(&first.store.agents, agent.id.as_str(), park_id)
            .await
            .unwrap());
        fixture.runtime.repair();

        // The replacement owner consumes the retry and publishes its attachment.
        // Fail confirmation after the claim, leaving the admitted attempt in the worker.
        let mut options = ClientOptions::parse(fixture.uri()).await.unwrap();
        options.app_name = Some(REMOVAL_CLIENT.into());
        let failing = Client::with_options(options).unwrap();
        let (owner, mut wakes) = fixture.owner_with_wake(&failing, "second").await;
        let admin = fixture.client.database("admin");
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"skip": 1_i32},
                "data": {"failCommands": ["update"], "appName": REMOVAL_CLIENT,
                    "namespace": format!("{}.agents", fixture.name), "errorCode": 2_i32},
            })
            .await
            .unwrap();
        let attachment = owner.reconnect(agent).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert!(matches!(
            attachment,
            Err(SandboxStoreError::Unavailable(reason))
                if reason == "consumed Agent inspection park was not retired"
        ));
        let consumed = fixture.park().await.expect("the consumed park remains");
        assert_ne!(consumed.get_str("id").unwrap(), park_id);
        assert!(consumed.get_bool("retry_claimed").unwrap());
        assert!(consumed.get_bool("probe_spent").unwrap());
        assert!(!consumed.contains_key("inspection_confirmed"));
        assert!(owner
            .store
            .agent_inspection_parked(&agent.id)
            .await
            .unwrap());
        assert!(matches!(wakes.try_recv(), Err(TryRecvError::Empty)));
        let counts = fixture.runtime.receiver_counts();

        owner
            .worker
            .poison_retained_retirements_for_test(&LiveAgentTarget {
                agent_id: agent.id.clone(),
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            });

        let sweep = owner.reconnect(agent).await;
        assert_eq!(fixture.park().await, Some(consumed));
        assert_eq!(fixture.runtime.receiver_counts(), counts);
        assert!(matches!(wakes.try_recv(), Err(TryRecvError::Empty)));
        assert!(matches!(
            sweep,
            Err(SandboxStoreError::Unavailable(reason))
                if reason == "retained retirement state was poisoned"
        ));
        fixture.client.database(&fixture.name).drop().await.unwrap();
    });
}

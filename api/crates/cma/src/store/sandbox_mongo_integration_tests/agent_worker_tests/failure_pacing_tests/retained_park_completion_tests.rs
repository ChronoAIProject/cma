//! Retained park review identity across removal, and completion after a failed confirmation.
use super::retained_park_regression_tests::{on_test_thread, Retained, REMOVAL_CLIENT};
use super::*;
use crate::store::agent_inspection_park::{recovery::consume, FIELD};
use mongodb::options::ClientOptions;

const COMPLETION: &str = "retained_park_review_identity_and_attached_completion";

#[test]
#[ignore = "requires a disposable MongoDB replica set"]
fn retained_park_review_identity_and_attached_completion() {
    on_test_thread(|| async {
        let fixture = Retained::start(COMPLETION, "auth").await;
        let agent = &fixture.agent;
        let first = fixture.owner(&fixture.client, "first").await;
        assert_eq!(first.reconnect(agent).await.unwrap(), 0);
        let park = fixture
            .park()
            .await
            .expect("a refused inspection must persist its park");
        let first_id = park.get_str("id").unwrap().to_owned();
        first.release(agent).await;
        assert!(consume(&first.store.agents, agent.id.as_str(), &first_id)
            .await
            .unwrap());
        fixture.runtime.repair();

        // The successor claims the park and attaches; its confirmation, the second Agent
        // update on its client, fails. It reports no success and wakes no command.
        let mut options = ClientOptions::parse(fixture.uri()).await.unwrap();
        options.app_name = Some(REMOVAL_CLIENT.into());
        let failing = Client::with_options(options).unwrap();
        let (second, mut wakes) = fixture.owner_with_wake(&failing, "second").await;
        let admin = fixture.client.database("admin");
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"skip": 1_i32},
                "data": {"failCommands": ["update"], "appName": REMOVAL_CLIENT,
                    "namespace": format!("{}.agents", fixture.name), "errorCode": 2_i32},
            })
            .await
            .unwrap();
        let unconfirmed = second.reconnect(agent).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert!(
            unconfirmed.is_err(),
            "an unconfirmed park does not report success"
        );
        let consumed = fixture.park().await.expect("the consumed park remains");
        let consumed_id = consumed.get_str("id").unwrap().to_owned();
        assert_ne!(consumed_id, first_id);
        assert!(consumed.get_bool("retry_claimed").unwrap());
        assert!(!consumed.contains_key("inspection_confirmed"));
        assert!(
            wakes.try_recv().is_err(),
            "commands wait for the park's retirement"
        );
        let counts = fixture.runtime.receiver_counts();

        // An operator requeues the same review. The attached owner's next sweep completes
        // the actual requeued review without a receiver exchange, then wakes once.
        let review = consume(&second.store.agents, agent.id.as_str(), &consumed_id).await;
        assert!(review.unwrap());
        let requeued = fixture.park().await.unwrap();
        assert_eq!(requeued.get_bool("retry").ok(), Some(true));
        assert_eq!(second.reconnect(agent).await.unwrap(), 0);
        assert!(
            !fixture.row().await.contains_key(FIELD),
            "the attached owner retires the requeued review"
        );
        assert_eq!(wakes.try_recv().unwrap(), agent.id);
        assert!(wakes.try_recv().is_err(), "the deferred commands wake once");
        assert_eq!(
            fixture.runtime.receiver_counts(),
            counts,
            "completion needs no receiver"
        );

        // A later refusal in the same conversation issues a fresh review identity.
        second.release(agent).await;
        fixture.runtime.refuse_again();
        let third = fixture.owner(&fixture.client, "third").await;
        assert_eq!(third.reconnect(agent).await.unwrap(), 0);
        let again = fixture.park().await.expect("the later refusal parks again");
        let again_id = again.get_str("id").unwrap().to_owned();
        assert!(again_id != first_id && again_id != consumed_id);
        assert!(
            !consume(&third.store.agents, agent.id.as_str(), &first_id)
                .await
                .unwrap(),
            "a retired review must not requeue a later refusal"
        );
        assert!(consume(&third.store.agents, agent.id.as_str(), &again_id)
            .await
            .unwrap());

        // A genuinely newer park supersedes a failed confirmation: the attached owner's sweep
        // leaves it intact and still wakes the deferred commands.
        third.release(agent).await;
        fixture.runtime.repair();
        let (fourth, mut wakes) = fixture.owner_with_wake(&failing, "fourth").await;
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"skip": 1_i32},
                "data": {"failCommands": ["update"], "appName": REMOVAL_CLIENT,
                    "namespace": format!("{}.agents", fixture.name), "errorCode": 2_i32},
            })
            .await
            .unwrap();
        let unconfirmed = fourth.reconnect(agent).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert!(
            unconfirmed.is_err(),
            "an unconfirmed park does not report success"
        );
        let consumed = fixture.park().await.expect("the consumed park remains");
        assert!(consumed.get_bool("retry_claimed").unwrap());
        let counts = fixture.runtime.receiver_counts();
        let mut newer = consumed.clone();
        newer.remove("retry_claimed");
        newer.remove("probe_spent");
        newer.insert("id", uuid::Uuid::new_v4().to_string());
        newer.insert("generation", consumed.get_i64("generation").unwrap() + 1);
        fixture.replace_park(Some(&newer)).await;
        assert_eq!(fourth.reconnect(agent).await.unwrap(), 0);
        assert_eq!(
            fixture.park().await,
            Some(newer),
            "a newer park is preserved"
        );
        assert_eq!(wakes.try_recv().unwrap(), agent.id);
        assert_eq!(
            fixture.runtime.receiver_counts(),
            counts,
            "completion needs no receiver"
        );
        fixture.client.database(&fixture.name).drop().await.unwrap();
    });
}

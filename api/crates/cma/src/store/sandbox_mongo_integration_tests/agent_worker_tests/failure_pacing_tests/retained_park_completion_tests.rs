//! Retained park review identity across removal, and completion after a failed confirmation.
use super::retained_park_regression_tests::{on_test_thread, Retained, REMOVAL_CLIENT};
use super::*;
use crate::store::agent_inspection_park::FIELD;
use mongodb::{bson::Bson, options::ClientOptions};
use tokio::sync::broadcast::error::TryRecvError;

const COMPLETION: &str = "retained_park_review_identity_and_attached_completion";

#[test]
#[ignore = "requires a disposable MongoDB replica set"]
fn retained_park_review_identity_and_attached_completion() {
    on_test_thread(|| async {
        let fixture = Retained::start(COMPLETION, "auth").await;
        let agent = &fixture.agent;
        let (first, mut refusal_wakes) = fixture.owner_with_wake(&fixture.client, "first").await;
        assert_eq!(first.reconnect(agent).await.unwrap(), 0);
        assert!(
            matches!(
                refusal_wakes.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ),
            "a parked refusal must not wake the command scheduler"
        );
        let park = fixture
            .park()
            .await
            .expect("a refused inspection must persist its park");
        let first_id = park.get_str("id").unwrap().to_owned();
        first.release(agent).await;
        assert!(first
            .store
            .core()
            .requeue_inspection_park(agent.id.as_str(), &first_id)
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
            matches!(
                wakes.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ),
            "commands wait for the park's retirement"
        );
        let counts = fixture.runtime.receiver_counts();

        // An operator requeues the same review. The attached owner's next sweep completes
        // the actual requeued review without a receiver exchange, then wakes once.
        let review = second
            .store
            .core()
            .requeue_inspection_park(agent.id.as_str(), &consumed_id)
            .await;
        assert!(review.unwrap());
        let requeued = fixture.park().await.unwrap();
        assert_eq!(requeued.get_bool("retry").ok(), Some(true));
        assert_eq!(second.reconnect(agent).await.unwrap(), 0);
        assert!(
            !fixture.row().await.contains_key(FIELD),
            "the attached owner retires the requeued review"
        );
        assert_eq!(wakes.try_recv().unwrap(), agent.id);
        assert!(
            matches!(
                wakes.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ),
            "the deferred commands wake once"
        );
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
            !third
                .store
                .core()
                .requeue_inspection_park(agent.id.as_str(), &first_id)
                .await
                .unwrap(),
            "a retired review must not requeue a later refusal"
        );
        assert!(third
            .store
            .core()
            .requeue_inspection_park(agent.id.as_str(), &again_id)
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
        let mut invalid_id = consumed.clone();
        invalid_id.insert("id", 7_i64);
        let mut missing_id = consumed.clone();
        missing_id.remove("id");
        let mut malformed_uuid = consumed.clone();
        malformed_uuid.insert("id", "malformed-review-id");
        let incomplete_successor = doc! {"id": uuid::Uuid::new_v4().to_string()};
        let mut incomplete_confirmation = consumed.clone();
        incomplete_confirmation.remove("binding");
        incomplete_confirmation.insert("inspection_confirmed", true);
        let mut invalid_successor_flag = consumed.clone();
        invalid_successor_flag.insert("id", uuid::Uuid::new_v4().to_string());
        invalid_successor_flag.insert("probe_spent", "true");
        let mut invalid_successor_generation = consumed.clone();
        invalid_successor_generation.insert("id", uuid::Uuid::new_v4().to_string());
        invalid_successor_generation.insert("generation", "2");
        let mut nonpositive_generation = invalid_successor_generation.clone();
        nonpositive_generation.insert("generation", 0_i64);
        let mut missing_generation = invalid_successor_generation.clone();
        missing_generation.remove("generation");
        let mut invalid_successor_epoch = consumed.clone();
        invalid_successor_epoch.insert("id", uuid::Uuid::new_v4().to_string());
        invalid_successor_epoch.insert("epoch", "invalid-epoch");
        let mut missing_confirmed_revision = consumed.clone();
        missing_confirmed_revision.insert("inspection_confirmed", true);
        missing_confirmed_revision.remove("revision");
        for malformed in [
            Bson::Int64(7),
            Bson::Document(invalid_id),
            Bson::Document(missing_id),
            Bson::Document(malformed_uuid),
            Bson::Document(incomplete_successor),
            Bson::Document(incomplete_confirmation),
            Bson::Document(invalid_successor_flag),
            Bson::Document(invalid_successor_generation),
            Bson::Document(nonpositive_generation),
            Bson::Document(missing_generation),
            Bson::Document(invalid_successor_epoch),
            Bson::Document(missing_confirmed_revision),
        ] {
            fourth
                .store
                .agents
                .update_one(
                    doc! {"_id": agent.id.as_str()},
                    doc! {"$set": {FIELD: &malformed}},
                )
                .await
                .unwrap();
            assert_eq!(fourth.reconnect(agent).await.unwrap(), 0);
            assert!(
                matches!(
                    wakes.try_recv(),
                    Err(tokio::sync::broadcast::error::TryRecvError::Empty)
                ),
                "a malformed park cannot release the wake"
            );
            assert_eq!(fixture.row().await.get(FIELD), Some(&malformed));
            assert_eq!(fixture.runtime.receiver_counts(), counts);
        }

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a disposable MongoDB replica set"]
async fn refused_retained_reconnect_propagates_park_write_failure() {
    const SELECTOR: &str = "refused_retained_reconnect_propagates_park_write_failure";
    tokio::spawn(Box::pin(async {
        let fixture = Box::pin(Retained::start(SELECTOR, "auth")).await;
        let mut options = ClientOptions::parse(fixture.uri()).await.unwrap();
        let app = "retained-park-write-fault";
        options.app_name = Some(app.into());
        let failing = Client::with_options(options).unwrap();
        let (owner, mut wakes) = fixture.owner_with_wake(&failing, "first").await;
        let admin = fixture.client.database("admin");
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
                "data": {"failCommands": ["update"], "appName": app,
                    "namespace": format!("{}.agents", fixture.name), "errorCode": 2_i32},
            })
            .await
            .unwrap();
        let result = owner.reconnect(&fixture.agent).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();

        assert!(
            matches!(result, Err(SandboxStoreError::Unavailable(_))),
            "{result:?}"
        );
        assert!(fixture.row().await.get(FIELD).is_none());
        let [challenges, _, _, acp] = fixture.runtime.receiver_counts();
        assert_eq!(challenges, 1, "the bound receiver refused the attempt");
        assert_eq!(acp, 0, "no attachment was opened");
        assert!(matches!(
            wakes.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        fixture.client.database(&fixture.name).drop().await.unwrap();
    }))
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a disposable MongoDB replica set"]
async fn malformed_consumable_probe_is_held_after_owner_restart() {
    const SELECTOR: &str = "malformed_consumable_probe_is_held_after_owner_restart";
    tokio::spawn(Box::pin(async {
        let fixture = Box::pin(Retained::start(SELECTOR, "auth")).await;
        let agent = &fixture.agent;
        let first = fixture.owner(&fixture.client, "first").await;
        assert_eq!(first.reconnect(agent).await.unwrap(), 0);
        let park = fixture
            .park()
            .await
            .expect("a refused inspection persisted its park");
        first.release(agent).await;
        drop(first);
        fixture.runtime.repair();

        let (restarted, mut wakes) = fixture.owner_with_wake(&fixture.client, "restarted").await;
        let counts = fixture.runtime.receiver_counts();
        for (flag, operator_retry) in [("probe_spent", true), ("retry_claimed", false)] {
            let mut malformed = park.clone();
            malformed.insert(flag, "true");
            if operator_retry {
                malformed.insert("retry", true);
            } else {
                malformed.insert("probe_at", mongodb::bson::DateTime::from_millis(0));
            }
            fixture.replace_park(Some(&malformed)).await;
            assert!(
                !restarted
                    .store
                    .agent_inspection_parked(&agent.id)
                    .await
                    .unwrap(),
                "the marker would be eligible for consumption without the decoder"
            );
            assert_eq!(restarted.reconnect(agent).await.unwrap(), 0);
            assert_eq!(fixture.park().await, Some(malformed));
            assert_eq!(fixture.runtime.receiver_counts(), counts);
            assert!(matches!(wakes.try_recv(), Err(TryRecvError::Empty)));
        }

        let mut unrelated = park.clone();
        unrelated
            .get_document_mut("connection")
            .unwrap()
            .insert("conversation_id", "different");
        unrelated.insert("probe_spent", "true");
        let mut missing_id = park.clone();
        missing_id.remove("id");
        missing_id.insert("retry", true);
        let mut malformed_id = missing_id.clone();
        malformed_id.insert("id", "invalid-uuid");
        let mut malformed_date = park.clone();
        malformed_date.insert("probe_at", "invalid-date");
        let mut malformed_date_retry = malformed_date.clone();
        malformed_date_retry.insert("retry", true);
        use layer2_core::agent_ownership::AgentPlacementTarget;
        use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;
        let target = AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        };
        for (name, malformed) in [
            ("unrelated flag", unrelated),
            ("missing id", missing_id),
            ("malformed id", malformed_id),
            ("malformed probe date", malformed_date),
            ("malformed probe date with retry", malformed_date_retry),
        ] {
            fixture.replace_park(Some(&malformed)).await;
            assert_eq!(restarted.reconnect(agent).await.unwrap(), 0, "{name}");
            let authority = restarted
                .manager
                .acquire_target(&target)
                .await
                .unwrap()
                .unwrap();
            let claim = Box::pin(authority.run(async {
                let current = restarted.store.get_agent(&agent.id).await.unwrap().unwrap();
                let candidate = AgentConnectionRecoveryCandidate::from_agent(&current).unwrap();
                let admission = restarted
                    .store
                    .admit_connection_retry(&candidate, SystemTime::now())
                    .await
                    .unwrap();
                let ConnectionRetryAdmission::Due(observed) = admission else {
                    panic!("{name}: expected the restart to observe the marker");
                };
                Box::pin(restarted.store.claim_retained_inspection(observed)).await
            }))
            .await
            .unwrap();
            assert!(
                matches!(claim, Err(SandboxStoreError::Corrupt(_))),
                "{name}"
            );
            assert_eq!(
                fixture.row().await.get_document(FIELD).unwrap(),
                &malformed,
                "{name}"
            );
            assert_eq!(fixture.runtime.receiver_counts(), counts, "{name}");
            assert!(
                matches!(
                    wakes.try_recv(),
                    Err(tokio::sync::broadcast::error::TryRecvError::Empty)
                ),
                "{name}"
            );
        }

        let mut valid_retry = park;
        valid_retry.insert("retry", true);
        fixture.replace_park(Some(&valid_retry)).await;
        assert_eq!(restarted.reconnect(agent).await.unwrap(), 1);
        assert_eq!(wakes.try_recv().unwrap(), agent.id);
        fixture.client.database(&fixture.name).drop().await.unwrap();
    }))
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a disposable MongoDB replica set"]
async fn attached_completion_rejects_invalid_retained_revision_and_epoch() {
    use layer2_core::agent_ownership::AgentPlacementTarget;
    use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;

    const SELECTOR: &str = "attached_completion_rejects_invalid_retained_revision_and_epoch";
    tokio::spawn(Box::pin(async {
        let fixture = Box::pin(Retained::start(SELECTOR, "auth")).await;
        let agent = &fixture.agent;
        let first = fixture.owner(&fixture.client, "first").await;
        assert_eq!(first.reconnect(agent).await.unwrap(), 0);
        let park = fixture.park().await.unwrap();
        first.release(agent).await;
        let (second, mut wakes) = fixture.owner_with_wake(&fixture.client, "second").await;
        let store = &second.store;
        assert!(store
            .core()
            .requeue_inspection_park(agent.id.as_str(), park.get_str("id").unwrap())
            .await
            .unwrap());
        let target = AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        };
        let authority = second
            .manager
            .acquire_target(&target)
            .await
            .unwrap()
            .unwrap();
        let observed = Box::pin(authority.run(async {
            let current = store.get_agent(&agent.id).await.unwrap().unwrap();
            let candidate = AgentConnectionRecoveryCandidate::from_agent(&current).unwrap();
            let admission = store
                .admit_connection_retry(&candidate, SystemTime::now())
                .await
                .unwrap();
            let ConnectionRetryAdmission::Due(observed) = admission else {
                panic!("operator retry must be due");
            };
            let claim = Box::pin(store.claim_retained_inspection(observed))
                .await
                .unwrap();
            let ConnectionRetryAdmission::Due(claimed) = claim else {
                panic!("operator retry must be consumed");
            };
            claimed
        }))
        .await
        .unwrap();
        let counts = fixture.runtime.receiver_counts();
        let consumed = fixture.park().await.unwrap();
        assert!(consumed.get_bool("retry_claimed").unwrap());

        let mut successor = consumed.clone();
        successor.insert("id", uuid::Uuid::new_v4().to_string());
        successor.insert("generation", consumed.get_i64("generation").unwrap() + 1);
        let mut confirmed = consumed.clone();
        confirmed.insert("inspection_confirmed", true);
        let mut bad_epoch = successor.clone();
        bad_epoch.insert("epoch", "invalid-epoch");
        let mut zero_epoch = successor.clone();
        zero_epoch.insert("epoch", 0_i64);
        let mut missing_revision = confirmed.clone();
        missing_revision.remove("revision");
        let mut negative_revision = confirmed.clone();
        negative_revision.insert("revision", -1_i64);
        for (bad, valid) in [
            (bad_epoch, &successor),
            (zero_epoch, &successor),
            (missing_revision, &confirmed),
            (negative_revision, &confirmed),
        ] {
            fixture.replace_park(Some(&bad)).await;
            assert!(matches!(
                Box::pin(store.complete_retained_inspection(&observed)).await,
                Err(SandboxStoreError::Corrupt(_))
            ));
            assert_eq!(fixture.row().await.get_document(FIELD).unwrap(), &bad);
            assert_eq!(fixture.runtime.receiver_counts(), counts);
            assert!(matches!(wakes.try_recv(), Err(TryRecvError::Empty)));
            fixture.replace_park(Some(valid)).await;
            assert!(Box::pin(store.complete_retained_inspection(&observed))
                .await
                .unwrap());
            assert_eq!(fixture.row().await.get_document(FIELD).unwrap(), valid);
            assert_eq!(fixture.runtime.receiver_counts(), counts);
            assert!(matches!(wakes.try_recv(), Err(TryRecvError::Empty)));
        }
        fixture.client.database(&fixture.name).drop().await.unwrap();
    }))
    .await
    .unwrap();
}

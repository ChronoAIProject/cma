use super::*;
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::Agent;
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn initial_token(observer: &MongoAgentObservation, agent: &Agent) -> AgentObservationToken {
    observer
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap()
        .authority
        .token
        .clone()
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_reconnect_follows_native_owner_while_previous_reader_is_live() {
    for periodic in [false, true] {
        let (db, old, agent) = setup().await;
        let previous = initial_token(&old, &agent).await;
        // Adding this member changes the preferred placement for the fixture's parent.
        let peer = register_observer(&db, "observer-peer").await;
        let native = peer.acquire(&agent.id).await.unwrap().unwrap();
        let successor = MongoAgentObservation::open(old.source.clone(), peer)
            .await
            .unwrap();
        let tokens = std::slice::from_ref(&previous);
        if periodic {
            old.leases
                .update_one(
                    lease::filter(&previous).unwrap(),
                    doc! {"$set": {"next_refresh_at": mongodb::bson::DateTime::from_millis(0)}},
                )
                .await
                .unwrap();
            let refreshed = old.refresh(tokens).await.unwrap();
            assert!(refreshed[0].snapshot.is_none());
            assert!(refreshed[0].until <= Instant::now());
        } else {
            assert!(old.fresh(tokens).await.unwrap()[0].is_err());
        }
        assert!(old.ready());
        assert!(old
            .peer_destination(&agent.id, &agent.created_at)
            .await
            .is_err());
        next_destination(&old, &successor, &agent, &previous).await;
        let owner = old
            .coordinator
            .store
            .owner(&agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner.token, native.token);
        db.drop().await.unwrap();
    }
}

async fn pin_lease(observer: &MongoAgentObservation, agent: &Agent) -> mongodb::ClientSession {
    let mut session = observer.source.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(observer
        .leases
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut session)
        .await
        .unwrap()
        .is_some());
    session
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn ordinary_observation_acquisition_survives_a_held_member_write() {
    let (db, observer, agent) = setup().await;
    let mut member_write = db.client().start_session().await.unwrap();
    start_transaction(&mut member_write).await.unwrap();
    let member = doc! {"_id": &observer.coordinator.instance_id};
    assert_eq!(
        observer
            .members
            .update_one(member, doc! {"$inc": {"effect_revision": 1_i64}})
            .session(&mut member_write)
            .await
            .unwrap()
            .matched_count,
        1
    );

    // Cold placement and normal expiry are independent of writes to the
    // member shared by every Agent assigned to this replica.
    let first = observer.destination(&agent.id, &agent.created_at).await;
    let renewed = if let Ok(first) = &first {
        let expired = mongodb::bson::DateTime::from_millis(0);
        assert_eq!(
            observer
                .leases
                .update_one(
                    lease::filter(&first.authority.token).unwrap(),
                    doc! {"$set": {"expires_at": expired, "next_refresh_at": expired}},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
        Some(observer.destination(&agent.id, &agent.created_at).await)
    } else {
        None
    };
    member_write.abort_guarded().await.unwrap();
    let first = first.unwrap();
    let renewed = renewed.unwrap().unwrap();
    assert_eq!(first.member.instance_id, observer.coordinator.instance_id);
    assert_eq!(first.authority.token.epoch, 1);
    assert_eq!(renewed.authority.token.epoch, 2);
    assert_eq!(renewed.member.instance_id, first.member.instance_id);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_reselection_fences_a_candidate_draining_or_heartbeating_after_snapshot() {
    for draining in [false, true] {
        let (db, observer, agent) = setup().await;
        let token = initial_token(&observer, &agent).await;
        assert_eq!(
            observer
                .members
                .delete_one(doc! {"_id": &token.instance_id})
                .await
                .unwrap()
                .deleted_count,
            1
        );
        let candidate = register_observer(&db, "observer-candidate").await;
        let mut session = pin_lease(&observer, &agent).await;
        candidate
            .store
            .heartbeat(&candidate.instance_id, draining)
            .await
            .unwrap();
        let result = observer
            .acquire_in_session(
                &agent.id,
                &agent.created_at,
                &candidate.instance_id,
                Some(&token),
                &mut session,
            )
            .await;
        assert!(matches!(result, Err(Error::Driver(error)) if is_confirmed_body_retry(&error)));
        let _ = session.abort_guarded().await;
        let row = observer
            .leases
            .find_one(lease::filter(&token).unwrap())
            .await
            .unwrap();
        assert!(row.is_some());
        let successor = MongoAgentObservation::open(observer.source.clone(), candidate)
            .await
            .unwrap();
        let result = successor.destination(&agent.id, &agent.created_at).await;
        if draining {
            assert!(matches!(
                result,
                Err(ObservationDestinationError::MemberUnavailable)
            ));
        } else {
            assert_eq!(result.unwrap().authority.token.epoch, token.epoch + 1);
        }
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_reselection_preserves_a_committed_refresh_then_fences_the_old_epoch() {
    let (db, observer, agent) = setup().await;
    let token = initial_token(&observer, &agent).await;
    let candidate = register_observer(&db, "observer-candidate").await;
    let filter = lease::filter(&token).unwrap();
    let past = mongodb::bson::DateTime::from_millis(0);
    observer
        .leases
        .update_one(filter.clone(), doc! {"$set": {"next_refresh_at": past}})
        .await
        .unwrap();
    let mut session = pin_lease(&observer, &agent).await;
    assert!(observer
        .refresh(std::slice::from_ref(&token))
        .await
        .unwrap()[0]
        .snapshot
        .is_some());
    observer
        .members
        .update_one(
            doc! {"_id": &token.instance_id},
            doc! {"$set": {"draining": true}},
        )
        .await
        .unwrap();
    let result = observer
        .acquire_in_session(
            &agent.id,
            &agent.created_at,
            &candidate.instance_id,
            Some(&token),
            &mut session,
        )
        .await;
    // The old member was healthy in the snapshot. Reuse inside that
    // transaction is harmless, but the current membership forbids routing it.
    assert_eq!(
        read_lease(&result.unwrap_or_else(|_| panic!("unexpected acquisition error")))
            .unwrap()
            .token,
        token
    );
    session.abort_guarded().await.unwrap();
    let refreshed = observer.leases.find_one(filter).await.unwrap().unwrap();
    let successor = MongoAgentObservation::open(observer.source.clone(), candidate)
        .await
        .unwrap();
    let new_token = initial_token(&successor, &agent).await;
    assert_eq!(new_token.epoch, token.epoch + 1);
    let current = observer
        .leases
        .find_one(lease::filter(&new_token).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(
        current.get_datetime("next_refresh_at").unwrap()
            >= refreshed.get_datetime("next_refresh_at").unwrap()
    );
    let old_refresh = observer
        .refresh(std::slice::from_ref(&token))
        .await
        .unwrap();
    assert_eq!(old_refresh.len(), 1);
    assert_eq!(old_refresh[0].token, token);
    assert!(old_refresh[0].until <= Instant::now());
    assert!(old_refresh[0].snapshot.is_none());
    assert_eq!(
        observer
            .leases
            .find_one(lease::filter(&new_token).unwrap())
            .await
            .unwrap(),
        Some(current)
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner with failpoints"]
async fn observation_reselection_does_not_expose_authority_after_an_unconfirmed_commit() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = format!("observation-commit-{}", uuid::Uuid::new_v4().simple());
    let starts = Arc::new(AtomicUsize::new(0));
    let observed_starts = starts.clone();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_bool("startTransaction").ok() == Some(true) {
                observed_starts.fetch_add(1, Ordering::SeqCst);
            }
        }
    }));
    let (db, observer, agent) =
        setup_with_client(mongodb::Client::with_options(options).unwrap()).await;
    let token = initial_token(&observer, &agent).await;
    observer
        .members
        .delete_one(doc! {"_id": &token.instance_id})
        .await
        .unwrap();
    let candidate = register_observer(&db, "observer-candidate").await;
    let successor = MongoAgentObservation::open(observer.source.clone(), candidate)
        .await
        .unwrap();
    starts.store(0, Ordering::SeqCst);
    let admin = db.client().database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 20_i32},
            "data": {
                "appName": &app, "failCommands": ["commitTransaction"],
                "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "synthetic acknowledgement loss"},
                "errorLabels": ["UnknownTransactionCommitResult"]
            }
        })
        .await
        .unwrap();
    let unknown = successor.destination(&agent.id, &agent.created_at).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(matches!(
        unknown,
        Err(ObservationDestinationError::Dependency(_))
    ));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    let before_recovery = successor
        .leases
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let persisted = read_lease(&before_recovery).unwrap().token;
    assert!([token.epoch, token.epoch + 1].contains(&persisted.epoch));
    let current = initial_token(&successor, &agent).await;
    assert_eq!(current.epoch, token.epoch + 1);
    if persisted.epoch == current.epoch {
        assert_eq!(current, persisted);
        assert_eq!(starts.load(Ordering::SeqCst), 1);
    } else {
        assert_eq!(persisted, token);
        assert_eq!(starts.load(Ordering::SeqCst), 2);
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_reselection_reaches_max_epoch_and_rolls_back_on_the_next_attempt() {
    let (db, observer, agent) = setup().await;
    let original = initial_token(&observer, &agent).await;
    let agent_filter = doc! {"_id": agent.id.as_str()};
    let changed = observer
        .leases
        .update_one(
            lease::filter(&original).unwrap(),
            doc! {"$set": {"epoch": i64::MAX - 1}},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    observer.coordinator.begin_drain().await;
    let candidate = register_observer(&db, "max-epoch-candidate").await;
    let successor = MongoAgentObservation::open(observer.source.clone(), candidate.clone())
        .await
        .unwrap();
    let max = initial_token(&successor, &agent).await;
    assert_eq!(max.epoch, i64::MAX as u64);
    assert_eq!(max.instance_id, candidate.instance_id);

    candidate.begin_drain().await;
    let replacement = register_observer(&db, "max-epoch-replacement").await;
    let attempt = MongoAgentObservation::open(observer.source.clone(), replacement.clone())
        .await
        .unwrap();
    let retained = attempt
        .leases
        .find_one(doc! {
            "_id": agent.id.as_str(), "epoch": i64::MAX,
            "$expr": {"$gt": ["$expires_at", "$$NOW"]}
        })
        .await
        .unwrap()
        .unwrap();
    let source = observer
        .source
        .agents
        .find_one(agent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let member_filter = doc! {"_id": {"$in": [&candidate.instance_id, &replacement.instance_id]}};
    let members = async || {
        attempt
            .members
            .find(member_filter.clone())
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect::<Vec<_>>()
            .await
            .unwrap()
    };
    let before_members = members().await;
    assert_eq!(before_members.len(), 2);
    assert!(matches!(
        attempt.destination(&agent.id, &agent.created_at).await,
        Err(ObservationDestinationError::Dependency(AgentReadError::Unavailable(message)))
            if message.contains("read custody incarnation or epoch changed")
    ));
    assert_eq!(
        attempt.leases.find_one(agent_filter.clone()).await.unwrap(),
        Some(retained)
    );
    assert_eq!(
        observer.source.agents.find_one(agent_filter).await.unwrap(),
        Some(source)
    );
    assert_eq!(members().await, before_members);
    assert_eq!(
        db.collection::<Document>(crate::store::agent_ownership::OWNERS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    db.drop().await.unwrap();
}

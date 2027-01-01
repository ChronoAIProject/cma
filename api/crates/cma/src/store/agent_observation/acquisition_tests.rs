use super::*;
use crate::store::{
    agent_ownership::MongoAgentOwnership,
    sandbox_mongo::{is_confirmed_body_retry, start_transaction},
    sandbox_mongo_integration_tests::resource_access_tests::fixture,
    transaction_terminal::GuardedTerminal as _,
};
use cma_core_store::agent_observation_lease::acquisition::AcquisitionError as Error;
use layer2_core::agent_ownership::{Member, PROTOCOL_VERSION};

#[path = "acquisition_fence_tests.rs"]
mod fencing;

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_rounds_do_not_contend_with_member_writes() {
    let (db, first, _) = setup().await;
    let member = doc! {"_id": &first.coordinator.instance_id};
    let read_member = || first.members.find_one(member.clone());
    let before = read_member().await.unwrap().unwrap();
    let second = MongoAgentObservation::open(first.source.clone(), first.coordinator.clone())
        .await
        .unwrap();
    assert!(second.allocate_refresh_round(Instant::now()).await.is_err());
    let deadline = || Instant::now() + Duration::from_secs(2);
    let (one, two) = tokio::join!(
        first.allocate_refresh_round(deadline()),
        second.allocate_refresh_round(deadline())
    );
    let (one, two) = (one.unwrap().unwrap(), two.unwrap().unwrap());
    assert_ne!(one, two);
    let later = first
        .allocate_refresh_round(deadline())
        .await
        .unwrap()
        .unwrap();
    assert!(one > 0 && two > 0 && later > one.max(two));
    assert_eq!(read_member().await.unwrap().unwrap(), before);
    for change in [
        doc! {"protocol": i64::from(PROTOCOL_VERSION) + 1},
        doc! {"protocol": i64::from(PROTOCOL_VERSION), "draining": true},
        doc! {"draining": false, "expires_at": mongodb::bson::DateTime::from_millis(0)},
    ] {
        first
            .members
            .update_one(member.clone(), doc! {"$set": change})
            .await
            .unwrap();
        assert_eq!(
            second.allocate_refresh_round(deadline()).await.unwrap(),
            None
        );
    }
    db.drop().await.unwrap();
}

async fn register_observer(db: &mongodb::Database, instance_id: &str) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(
        Arc::new(
            MongoAgentOwnership::open(db.client(), db.name())
                .await
                .unwrap(),
        ),
        Member {
            instance_id: instance_id.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://127.0.0.1:1".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 256,
        },
    )
    .await
    .unwrap()
}

async fn setup() -> (
    mongodb::Database,
    Arc<MongoAgentObservation>,
    layer2_core::sandbox::Agent,
) {
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    setup_with_client(client).await
}

async fn setup_with_client(
    client: mongodb::Client,
) -> (
    mongodb::Database,
    Arc<MongoAgentObservation>,
    layer2_core::sandbox::Agent,
) {
    let name = format!("observer_erasure_{}", uuid::Uuid::new_v4().simple());
    let (source, target) = fixture(&client, &name).await;
    let agent = source
        .resource_access_snapshot(&target)
        .await
        .unwrap()
        .lineage
        .agent
        .unwrap();
    let db = client.database(&name);
    let coordinator = register_observer(&db, "observer").await;
    let observer = MongoAgentObservation::open(Arc::new(source), coordinator)
        .await
        .unwrap();
    (db, observer, agent)
}

async fn next_destination(
    old: &MongoAgentObservation,
    successor: &MongoAgentObservation,
    agent: &layer2_core::sandbox::Agent,
    previous: &AgentObservationToken,
) {
    let (left, right) = tokio::join!(
        successor.destination(&agent.id, &agent.created_at),
        successor.destination(&agent.id, &agent.created_at)
    );
    let next = left.unwrap().authority.token.clone();
    assert_eq!(next, right.unwrap().authority.token);
    assert_eq!(next.epoch, previous.epoch + 1);
    assert_eq!(next.instance_id, successor.coordinator.instance_id);
    assert_eq!(next.created_at, previous.created_at);
    assert!(successor.fresh(std::slice::from_ref(&next)).await.unwrap()[0].is_ok());
    assert!(old.fresh(std::slice::from_ref(previous)).await.unwrap()[0].is_err());
    let old_refresh = old.refresh(std::slice::from_ref(previous)).await.unwrap();
    assert_eq!(old_refresh.len(), 1);
    assert_eq!(&old_refresh[0].token, previous);
    assert!(old_refresh[0].snapshot.is_none());
    assert!(old_refresh[0].until <= Instant::now());
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_followup_reuses_healthy_idle_custody_without_renewal() {
    let (db, observer, agent) = setup().await;
    let previous = observer
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap();
    let filter = doc! {"_id": agent.id.as_str()};
    let before = observer
        .leases
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let peer = register_observer(&db, "observer-peer").await;
    let successor = MongoAgentObservation::open(observer.source.clone(), peer)
        .await
        .unwrap();
    let next = successor
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap();
    assert_eq!(next.authority.token, previous.authority.token);
    assert_eq!(
        observer.leases.find_one(filter).await.unwrap(),
        Some(before)
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_destination_renews_near_expiry_idle_lease_preserving_epoch() {
    let (db, observer, agent) = setup().await;
    let previous = observer
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap();
    let membership = observer.observation_membership().await.unwrap();
    let soon = mongodb::bson::DateTime::from_millis(membership.now_ms + 500);
    let past = mongodb::bson::DateTime::from_millis(0);
    assert_eq!(
        observer
            .leases
            .update_one(
                lease::filter(&previous.authority.token).unwrap(),
                doc! {"$set": {"expires_at": soon, "next_refresh_at": past}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let peer = register_observer(&db, "observer-peer").await;
    let successor = MongoAgentObservation::open(observer.source.clone(), peer)
        .await
        .unwrap();
    let next = successor
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap();
    assert_eq!(next.authority.token, previous.authority.token);
    tokio::time::sleep(Duration::from_millis(700)).await;
    let verified = observer
        .peer_destination(&agent.id, &agent.created_at)
        .await
        .unwrap();
    assert_eq!(verified.authority.token, previous.authority.token);
    db.drop().await.unwrap();
}

async fn observation_followup_reselects(disposition: &str) {
    let (db, observer, agent) = setup().await;
    let previous = observer
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap()
        .authority
        .token
        .clone();
    let members = db.collection::<Document>(crate::store::agent_ownership::MEMBERS);
    let member = doc! {"_id": &previous.instance_id};
    let lease = doc! {"_id": agent.id.as_str()};
    let past = mongodb::bson::DateTime::from_millis(0);
    match disposition {
        "draining" => {
            assert_eq!(
                members
                    .update_one(member, doc! {"$set": {"draining": true}})
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
        }
        "expired_member" => {
            assert_eq!(
                members
                    .update_one(member, doc! {"$set": {"expires_at": past}})
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
        }
        "missing_member" | "expired_lease" => {
            assert_eq!(members.delete_one(member).await.unwrap().deleted_count, 1);
        }
        _ => panic!("unknown fixture disposition"),
    }
    if disposition == "expired_lease" {
        assert_eq!(
            observer
                .leases
                .update_one(
                    lease.clone(),
                    doc! {"$set": {"expires_at": past, "next_refresh_at": past}}
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
    } else {
        assert!(observer
            .leases
            .find_one(doc! {"_id": agent.id.as_str(), "$expr": {"$gt": ["$expires_at", "$$NOW"]}})
            .await
            .unwrap()
            .is_some());
    }
    let peer = register_observer(&db, "observer-peer").await;
    let successor = MongoAgentObservation::open(observer.source.clone(), peer)
        .await
        .unwrap();
    let retained = observer
        .leases
        .find_one(lease.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(successor
        .peer_destination(&agent.id, &agent.created_at)
        .await
        .is_err());
    assert_eq!(
        observer.leases.find_one(lease.clone()).await.unwrap(),
        Some(retained)
    );
    next_destination(&observer, &successor, &agent, &previous).await;
    assert_eq!(observer.leases.count_documents(lease).await.unwrap(), 1);
    assert_eq!(
        db.collection::<Document>(crate::store::agent_ownership::OWNERS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_followup_reselects_with_valid_lease_and_missing_member() {
    observation_followup_reselects("missing_member").await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_followup_reselects_with_valid_lease_and_expired_member() {
    observation_followup_reselects("expired_member").await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_followup_reselects_with_valid_lease_and_draining_member() {
    observation_followup_reselects("draining").await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_followup_reselects_expired_lease_without_deleting_watermark() {
    observation_followup_reselects("expired_lease").await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_followup_refuses_incompatible_retained_member() {
    let (db, observer, agent) = setup().await;
    let prior = observer
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap();
    let filter = doc! {"_id": agent.id.as_str()};
    let row = observer.leases.find_one(filter.clone()).await.unwrap();
    let peer = register_observer(&db, "observer-peer").await;
    let successor = MongoAgentObservation::open(observer.source.clone(), peer)
        .await
        .unwrap();
    db.collection::<Document>(crate::store::agent_ownership::MEMBERS)
        .update_one(
            doc! {"_id": &prior.authority.token.instance_id},
            doc! {"$set": {"protocol": i64::from(PROTOCOL_VERSION) + 1, "draining": true}},
        )
        .await
        .unwrap();
    assert!(matches!(
        successor.destination(&agent.id, &agent.created_at).await,
        Err(ObservationDestinationError::Dependency(_))
    ));
    assert_eq!(observer.leases.find_one(filter).await.unwrap(), row);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn old_snapshot_cannot_recreate_erased_observer_and_refresh_does_not_upsert() {
    let (db, observer, agent) = setup().await;
    let token = observer
        .destination(&agent.id, &agent.created_at)
        .await
        .unwrap()
        .authority
        .token
        .clone();
    let mut session = db.client().start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    // Pin a snapshot that still contains the source and live observer.
    assert!(observer
        .source
        .agents
        .find_one(doc! {"_id":agent.id.as_str()})
        .session(&mut session)
        .await
        .unwrap()
        .is_some());
    observer
        .source
        .agents
        .delete_one(doc! {"_id":agent.id.as_str()})
        .await
        .unwrap();
    observer
        .leases
        .delete_one(doc! {"_id":agent.id.as_str()})
        .await
        .unwrap();
    let result = observer
        .acquire_in_session(&agent.id, &agent.created_at, "observer", None, &mut session)
        .await;
    assert!(matches!(result, Err(Error::Driver(error)) if is_confirmed_body_retry(&error)));
    let _ = session.abort_transaction().await;
    assert!(observer
        .destination(&agent.id, &agent.created_at)
        .await
        .is_err());
    assert!(observer
        .refresh(std::slice::from_ref(&token))
        .await
        .unwrap()[0]
        .snapshot
        .is_none());
    assert!(observer.fresh(std::slice::from_ref(&token)).await.unwrap()[0].is_err());
    assert_eq!(observer.leases.count_documents(doc! {}).await.unwrap(), 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn delayed_acquisition_cannot_replace_a_new_agent_incarnation() {
    let (db, observer, agent) = setup().await;
    let mut replacement = agent.clone();
    replacement.created_at = "2026-11-20T00:00:00Z".into();
    observer
        .source
        .agents
        .replace_one(
            doc! {"_id":agent.id.as_str()},
            crate::store::agents::agent_document(&replacement).unwrap(),
        )
        .await
        .unwrap();
    assert!(observer
        .destination(&agent.id, &agent.created_at)
        .await
        .is_err());
    assert_eq!(observer.leases.count_documents(doc! {}).await.unwrap(), 0);
    let fresh = observer
        .destination(&replacement.id, &replacement.created_at)
        .await
        .unwrap();
    assert_eq!(fresh.authority.token.created_at, replacement.created_at);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn concurrent_readers_reuse_one_fenced_lease_without_exhausting_retries() {
    use futures_util::StreamExt;
    let (db, observer, agent) = setup().await;
    let tokens = futures_util::stream::iter(0..100)
        .map(|_| async {
            observer
                .destination(&agent.id, &agent.created_at)
                .await
                .unwrap()
                .authority
                .token
                .clone()
        })
        .buffer_unordered(32)
        .collect::<Vec<_>>()
        .await;
    assert_eq!(tokens.len(), 100);
    assert!(tokens.iter().all(|token| token == &tokens[0]));
    assert_eq!(observer.leases.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(
        db.collection::<Document>(crate::store::agent_ownership::OWNERS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn unknown_source_version_aborts_the_guard_and_never_inserts_an_observer() {
    let (db, observer, agent) = setup().await;
    let mut original = observer
        .source
        .agents
        .find_one(doc! {"_id":agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    original.insert("document_schema_version", 99_i64);
    observer
        .source
        .agents
        .replace_one(doc! {"_id":agent.id.as_str()}, original.clone())
        .await
        .unwrap();
    assert!(observer
        .destination(&agent.id, &agent.created_at)
        .await
        .is_err());
    assert_eq!(
        observer
            .source
            .agents
            .find_one(doc! {"_id":agent.id.as_str()})
            .await
            .unwrap(),
        Some(original)
    );
    assert_eq!(observer.leases.count_documents(doc! {}).await.unwrap(), 0);
    db.drop().await.unwrap();
}

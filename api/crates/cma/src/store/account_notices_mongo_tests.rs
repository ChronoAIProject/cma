//! Runs against a disposable replica set: the notice's own id, the
//! database clock and the conditional first write are what make a notice
//! delivered twice, or to two replicas at once, one notice.
use super::*;
use crate::store::guild_launch::MongoGuildLaunchGrantStore;
use crate::store::migrations::account_notices as schema;
use layer2_core::guild_shares::{
    launch::{
        GuildLaunchAccess, GuildLaunchEndPhase, GuildLaunchEndReason, GuildLaunchGrant,
        GuildLaunchGrantId, GuildLaunchGrantState, GuildLaunchGrantStore,
    },
    GuildShareId,
};
use layer2_core::AgentId;
use std::time::{Duration, SystemTime};

const PERSON: &str = "person-a";

async fn database() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    client.database(&format!(
        "cma_account_notices_{}",
        uuid::Uuid::new_v4().simple()
    ))
}

async fn migrated() -> Database {
    let database = database().await;
    crate::store::prepare_account_notices_for_test(&database).await;
    database
}

/// A time `seconds` away from this machine's clock, which the disposable
/// database shares.
fn at(seconds: i64) -> String {
    let offset = Duration::from_secs(seconds.unsigned_abs());
    let now = SystemTime::now();
    layer2_core::rfc3339_at(if seconds < 0 {
        now - offset
    } else {
        now + offset
    })
}

fn notice(id: &str, subject: &str) -> AccountDisableNotice {
    AccountDisableNotice {
        notice_id: id.into(),
        subject: SubjectId::new(subject),
        disabled_at: at(-30),
    }
}

async fn row(database: &Database, id: &str) -> Document {
    let rows = database.collection::<Document>(COLLECTION);
    rows.find_one(doc! {"_id":id}).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn serving_waits_for_the_schema_step_and_refuses_drift() {
    let database = database().await;
    const UNMIGRATED: Result<(), &str> = Err("account notice schema must be migrated");
    assert_eq!(ready(&database).await, UNMIGRATED);
    let mut pending = schema::inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 3);
    assert!(database.list_collection_names().await.unwrap().is_empty());
    let (collection, last) = pending.pop().unwrap();
    assert_eq!(collection, COLLECTION);
    for (_, index) in pending {
        assert!(schema::create(&database, index).await.unwrap());
    }
    assert_eq!(ready(&database).await, UNMIGRATED);
    assert!(schema::create(&database, last.clone()).await.unwrap());
    assert!(!schema::create(&database, last).await.unwrap());
    assert!(schema::inspect(&database).await.unwrap().is_empty());
    let other = doc! {"name":"other","key":{"received_at":1}};
    assert!(schema::create(&database, other).await.is_err());
    // The disposable replica set authenticates no user, so the schema check
    // passes and the privilege check is the one that still refuses.
    assert_eq!(
        ready(&database).await,
        Err("account notice authority is incomplete")
    );
    database
        .run_command(doc! {"createIndexes":COLLECTION,
        "indexes":[{"name":"unexpected","key":{"received_at":1}}]})
        .await
        .unwrap();
    assert_eq!(ready(&database).await, Err("account notice index drift"));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_notice_is_one_document_stamped_by_the_database_however_often_it_arrives() {
    let database = migrated().await;
    let store = MongoAccountNoticeStore::handles(&database);
    let first = notice("notice-1", PERSON);
    let before = at(-1);
    assert_eq!(store.record(&first).await, Ok(true));
    let after = at(1);

    let stored = row(&database, "notice-1").await;
    assert_eq!(stored.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(stored.get_str("subject").unwrap(), PERSON);
    let hash = subject_hash(&SubjectId::new(PERSON));
    assert_eq!(stored.get_str("subject_hash").unwrap(), hash);
    assert_eq!(stored.get_str("disabled_at").unwrap(), first.disabled_at);
    assert_eq!(stored.get_str("state").unwrap(), "pending");
    let received = stored.get_str("received_at").unwrap();
    assert!(before.as_str() <= received && received <= after.as_str());
    assert_eq!(stored.get_str("due_at").unwrap(), received);
    // Removed a week after it arrived.
    let expires = stored.get_datetime("expire_at").unwrap().timestamp_millis() / 1000;
    let arrived = i64::try_from(layer2_core::seconds_from_rfc3339(received).unwrap()).unwrap();
    assert!((expires - arrived - 7 * 24 * 3600).abs() <= 1);
    assert_eq!(stored.len(), 9);

    // Delivered again, even naming someone else and another moment, it is
    // the notice already recorded.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let mut again = notice("notice-1", "person-b");
    again.disabled_at = at(-600);
    assert_eq!(store.record(&again).await, Ok(false));
    assert_eq!(row(&database, "notice-1").await, stored);

    // Several replicas given the same new notice at once record it once.
    let stores: Vec<_> = (0..8)
        .map(|_| MongoAccountNoticeStore::handles(&database))
        .collect();
    let second = notice("notice-2", PERSON);
    let recorded = stores.iter().map(|store| store.record(&second));
    let recorded = futures_util::future::join_all(recorded).await;
    assert!(recorded.iter().all(Result::is_ok), "{recorded:?}");
    assert_eq!(recorded.iter().filter(|new| **new == Ok(true)).count(), 1);
    let rows = database.collection::<Document>(COLLECTION);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);

    // A moment that is not in the stored format is not recorded at all.
    let mut unstamped = notice("notice-3", PERSON);
    unstamped.disabled_at = "2026-12-24T08:00:00.250Z".into();
    assert_eq!(
        store.record(&unstamped).await,
        Err(AccountNoticesUnavailable)
    );
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_notice_is_due_until_it_is_put_off_or_finished_and_then_forgets_its_person() {
    let database = migrated().await;
    let store = MongoAccountNoticeStore::handles(&database);
    for id in ["notice-1", "notice-2", "notice-3"] {
        assert_eq!(store.record(&notice(id, PERSON)).await, Ok(true));
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    let ids = |due: Vec<DueAccountNotice>| -> Vec<String> {
        due.into_iter().map(|row| row.notice.notice_id).collect()
    };
    // Earliest first, and no more than asked for.
    let all = store.due(10).await.unwrap();
    assert_eq!(all[0].notice.subject, SubjectId::new(PERSON));
    assert_eq!(
        all[0].received_at,
        row(&database, "notice-1")
            .await
            .get_str("received_at")
            .unwrap()
    );
    assert_eq!(ids(all), ["notice-1", "notice-2", "notice-3"]);
    assert_eq!(ids(store.due(2).await.unwrap()), ["notice-1", "notice-2"]);

    // Put off, a notice is not due before then and still names its person.
    store.put_off("notice-1", &at(3600)).await.unwrap();
    assert_eq!(ids(store.due(10).await.unwrap()), ["notice-2", "notice-3"]);
    let waiting = row(&database, "notice-1").await;
    assert_eq!(waiting.get_str("subject").unwrap(), PERSON);
    store.put_off("notice-1", &at(-5)).await.unwrap();
    assert_eq!(
        ids(store.due(10).await.unwrap()),
        ["notice-1", "notice-2", "notice-3"]
    );
    assert_eq!(
        store.put_off("notice-1", "soon").await,
        Err(AccountNoticesUnavailable)
    );

    // Finished, it is due no more and its person is gone from the record.
    store.finish("notice-2").await.unwrap();
    store.finish("notice-2").await.unwrap();
    assert_eq!(ids(store.due(10).await.unwrap()), ["notice-1", "notice-3"]);
    let finished = row(&database, "notice-2").await;
    assert_eq!(finished.get_str("state").unwrap(), "finished");
    assert!(!finished.contains_key("subject"));
    assert!(finished.contains_key("subject_hash") && finished.contains_key("expire_at"));
    // Neither putting it off nor a repeated delivery brings it back.
    store.put_off("notice-2", &at(-5)).await.unwrap();
    assert_eq!(store.record(&notice("notice-2", PERSON)).await, Ok(false));
    assert_eq!(row(&database, "notice-2").await, finished);
    assert_eq!(ids(store.due(10).await.unwrap()), ["notice-1", "notice-3"]);
    // Nothing happens to a notice that was never recorded.
    store.finish("notice-9").await.unwrap();
    store.put_off("notice-9", &at(0)).await.unwrap();

    // A document that cannot be read is passed over and left as it is.
    let rows = database.collection::<Document>(COLLECTION);
    rows.update_one(
        doc! {"_id":"notice-3"},
        doc! {"$set":{"subject":"person-b"}},
    )
    .await
    .unwrap();
    assert_eq!(ids(store.due(10).await.unwrap()), ["notice-1"]);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 3);
    database.drop().await.unwrap();
}

fn grant(owner: &str, granted_at: &str) -> GuildLaunchGrant {
    GuildLaunchGrant {
        grant_id: GuildLaunchGrantId::generate(),
        owner: SubjectId::new(owner),
        guild_workspace_id: "gws_alpha".into(),
        share_id: GuildShareId::generate(),
        agent_id: AgentId("agt_a".into()),
        mapping_version: 1,
        access: GuildLaunchAccess::Owner,
        state: GuildLaunchGrantState::Active,
        end: None,
        granted_at: granted_at.into(),
        expires_at: at(3600),
        used_total: 0,
        usage_day: granted_at[..10].into(),
        used_today: 0,
        admission_fence: 0,
        key_sha256: layer2_core::document_artifacts::digest(granted_at.as_bytes()),
        owner_last_disabled_ms: None,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn one_write_ends_what_an_owner_gave_up_to_a_moment_and_nothing_else() {
    let database = database().await;
    crate::store::prepare_guild_shares_for_test(&database).await;
    crate::store::prepare_guild_launch_for_test(&database).await;
    let grants = MongoGuildLaunchGrantStore::handles(&database);
    let owner = SubjectId::new(PERSON);
    let (old, older, new) = (
        grant(PERSON, &at(-120)),
        grant(PERSON, &at(-600)),
        grant(PERSON, &at(-10)),
    );
    let theirs = grant("person-b", &at(-600));
    let mut gone = grant(PERSON, &at(-900));
    for given in [&old, &older, &new, &theirs, &gone] {
        grants.insert(given).await.unwrap();
    }
    // One of theirs had already expired and been ended as such.
    gone = grants
        .end(&gone.grant_id, GuildLaunchEndReason::ShareChanged)
        .await
        .unwrap()
        .unwrap();

    let state = |id: &GuildLaunchGrantId| {
        let (grants, id) = (&grants, id.clone());
        async move { grants.get(&id).await.unwrap().unwrap() }
    };
    // Before anything of theirs.
    assert_eq!(grants.end_for_owner(&owner, &at(-3600)).await, Ok(0));
    // Up to a minute ago: the two given before then, in one write.
    let before = at(-1);
    assert_eq!(grants.end_for_owner(&owner, &at(-60)).await, Ok(2));
    for ended in [&old, &older] {
        let ended = state(&ended.grant_id).await;
        assert_eq!(ended.state, GuildLaunchGrantState::Ended);
        let end = ended.end.unwrap();
        assert_eq!(end.reason, GuildLaunchEndReason::Revoked);
        assert_eq!(end.phase, GuildLaunchEndPhase::Stopping);
        assert!(before <= end.at && end.at <= at(1));
    }
    // The one given later stands, as does another owner's, and what had
    // already ended keeps the end it had.
    assert_eq!(state(&new.grant_id).await, new);
    assert_eq!(state(&theirs.grant_id).await, theirs);
    assert_eq!(state(&gone.grant_id).await, gone);
    // Repeating it ends nothing more; a later bound reaches the last one.
    assert_eq!(grants.end_for_owner(&owner, &at(-60)).await, Ok(0));
    assert_eq!(grants.end_for_owner(&owner, &at(0)).await, Ok(1));
    assert_eq!(grants.end_for_owner(&owner, &at(0)).await, Ok(0));
    // The bound is compared as text, so only a stored-format stamp is taken.
    let late = grant(PERSON, &at(0));
    grants.insert(&late).await.unwrap();
    for bound in ["", "9", "2099", "2099-01-01T00:00:00+00:00"] {
        let refused = grants.end_for_owner(&owner, bound).await;
        assert_eq!(
            refused,
            Err(layer2_core::guild_shares::GuildShareError::Unavailable)
        );
    }
    assert_eq!(state(&late.grant_id).await, late);
    database.drop().await.unwrap();
}

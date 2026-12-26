//! Runs against a disposable replica set: a claim is what keeps two
//! replicas from telling a workspace the same thing twice.
use super::*;
use crate::store::migrations::guild_registrations as schema;
use std::time::Duration;

const WORKSPACE: &str = "gws_alpha";
const HOUR_MILLIS: i64 = 3_600_000;
const PAUSED: GuildTold = GuildTold::Listed {
    availability: GuildAvailability::Paused,
};

async fn database() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    client.database(&format!(
        "cma_guild_registrations_{}",
        uuid::Uuid::new_v4().simple()
    ))
}

async fn migrated() -> (Database, MongoGuildRegistrationStore) {
    let database = database().await;
    crate::store::prepare_guild_registrations_for_test(&database).await;
    let store = MongoGuildRegistrationStore::handles(&database);
    (database, store)
}

fn share(id: &str) -> GuildShareId {
    GuildShareId(id.into())
}

async fn row(database: &Database, id: &str) -> Option<Document> {
    let rows = database.collection::<Document>(COLLECTION);
    rows.find_one(doc! {"_id":id}).await.unwrap()
}

/// Rewrites a record the way time passing would.
async fn rewrite(database: &Database, id: &str, change: Document) {
    let rows = database.collection::<Document>(COLLECTION);
    let written = rows.update_one(doc! {"_id":id}, change).await.unwrap();
    assert_eq!(written.matched_count, 1);
}

fn ago(millis: i64) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() - millis)
}

/// How far from now a recorded time is, in seconds.
fn from_now(row: &Document, field: &str) -> i64 {
    let at = row.get_datetime(field).unwrap().timestamp_millis();
    (at - DateTime::now().timestamp_millis()) / 1000
}

fn about(seconds: i64, expected: u64) -> bool {
    let expected = i64::try_from(expected).unwrap();
    (expected - 30..=expected + 30).contains(&seconds)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn serving_waits_for_the_schema_step_and_refuses_drift() {
    let database = database().await;
    const UNMIGRATED: Result<(), &str> = Err("guild registration schema must be migrated");
    assert_eq!(ready(&database).await, UNMIGRATED);
    let pending = schema::inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 2);
    assert!(database.list_collection_names().await.unwrap().is_empty());
    for (collection, index) in pending {
        assert_eq!(collection, COLLECTION);
        assert!(schema::create(&database, index.clone()).await.unwrap());
        assert!(!schema::create(&database, index).await.unwrap());
    }
    assert!(schema::inspect(&database).await.unwrap().is_empty());
    // The disposable replica set authenticates no user, so the schema check
    // passes and the privilege check is the one that still refuses. A
    // credential that holds the privileges is served in the authority test.
    const UNPRIVILEGED: Result<(), &str> = Err("guild registration authority is incomplete");
    assert_eq!(ready(&database).await, UNPRIVILEGED);

    // An index nobody declared is drift, and serving stops for it.
    database
        .run_command(doc! {"createIndexes": COLLECTION,
        "indexes": [{"name": "unexpected", "key": {"told": 1}}]})
        .await
        .unwrap();
    const DRIFT: Result<(), &str> = Err("guild registration index drift");
    assert_eq!(ready(&database).await, DRIFT);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_share_has_one_record_and_one_replica_works_on_it_at_a_time() {
    let (database, one) = migrated().await;
    let two = MongoGuildRegistrationStore::handles(&database);
    let (a, b) = (share("gsh_a"), share("gsh_b"));
    assert_eq!(one.claim().await, Ok(None));
    assert_eq!(one.get(&a).await, Ok(None));

    // Two replicas find the same grant at once.
    let (first, second) = tokio::join!(one.enroll(&a, WORKSPACE), two.enroll(&a, WORKSPACE));
    assert_eq!((first, second), (Ok(()), Ok(())));
    let rows = database.collection::<Document>(COLLECTION);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
    let asked = [a.clone(), b.clone()];
    assert_eq!(one.enrolled(&asked).await, Ok(vec![a.clone()]));
    assert_eq!(one.enrolled(&[]).await, Ok(vec![]));
    let fresh = one.get(&a).await.unwrap().unwrap();
    let expected = GuildRegistration {
        share_id: a.clone(),
        guild_workspace_id: WORKSPACE.into(),
        agent_ref: None,
        told: None,
        confirmed: false,
        stale: false,
        attempts: 0,
        refusal: None,
        claim: 0,
    };
    assert_eq!(fresh, expected);

    // It is due at once, and both replicas reach for it: one has it.
    let (first, second) = tokio::join!(one.claim(), two.claim());
    let claims = [first.unwrap(), second.unwrap()];
    let claimed: Vec<_> = claims.into_iter().flatten().collect();
    assert_eq!(claimed.len(), 1);
    let claimed = claimed.into_iter().next().unwrap();
    assert_eq!(claimed.claim, 1);
    // Nobody else has it while the claim lasts, about a minute.
    assert_eq!(two.claim().await, Ok(None));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(about(from_now(&stored, "lease_until"), CLAIM_SECONDS));
    // Enrolling again changes nothing of a record that is there.
    one.enroll(&a, "gws_other").await.unwrap();
    assert_eq!(row(&database, "gsh_a").await.unwrap(), stored);

    // The replica that had it is lost. When its claim has run out another
    // takes the record, and whatever the first still writes is refused.
    rewrite(&database, "gsh_a", doc! {"$set":{"lease_until":ago(1000)}}).await;
    let taken = two.claim().await.unwrap().unwrap();
    assert_eq!(taken.claim, 2);
    let confirmed = GuildRegistrationStep::Confirmed {
        agent_ref: "agt_late".into(),
    };
    assert_eq!(one.intend(&claimed, &PAUSED).await, Ok(false));
    assert_eq!(one.settle(&claimed, &confirmed).await, Ok(false));
    assert_eq!(one.remove(&claimed).await, Ok(false));
    let untouched = row(&database, "gsh_a").await.unwrap();
    assert!(!untouched.contains_key("told") && !untouched.contains_key("agent_ref"));
    // The one that has it writes, and removes.
    assert_eq!(two.intend(&taken, &PAUSED).await, Ok(true));
    assert_eq!(two.remove(&taken).await, Ok(true));
    assert_eq!(two.remove(&taken).await, Ok(false));
    assert_eq!(row(&database, "gsh_a").await, None);

    // Of several that are due, the one due longest comes first.
    for id in ["gsh_c", "gsh_d", "gsh_e"] {
        one.enroll(&share(id), WORKSPACE).await.unwrap();
    }
    rewrite(&database, "gsh_c", doc! {"$set":{"due_at":ago(1000)}}).await;
    rewrite(&database, "gsh_d", doc! {"$set":{"due_at":ago(5000)}}).await;
    let later = DateTime::from_millis(DateTime::now().timestamp_millis() + HOUR_MILLIS);
    rewrite(&database, "gsh_e", doc! {"$set":{"due_at":later}}).await;
    let order = [one.claim().await, two.claim().await, one.claim().await];
    let order: Vec<_> = order
        .into_iter()
        .map(|claimed| claimed.unwrap().map(|claimed| claimed.share_id.0))
        .collect();
    let expected = [Some("gsh_d".to_owned()), Some("gsh_c".to_owned()), None];
    assert_eq!(order, expected);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn each_step_is_recorded_on_the_servers_clock() {
    let (database, store) = migrated().await;
    let a = share("gsh_a");
    store.enroll(&a, WORKSPACE).await.unwrap();
    let claimed = store.claim().await.unwrap().unwrap();

    // What is about to be told is on record before it is told.
    assert_eq!(store.intend(&claimed, &PAUSED).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_str("told").ok(), Some("listed"));
    assert_eq!(stored.get_str("availability").ok(), Some("paused"));
    assert_eq!(stored.get_bool("confirmed").ok(), Some(false));
    assert!(!stored.contains_key("expire_at"));

    // The workspace confirms, under an id of its own that is kept as it
    // is, whatever it looks like.
    let confirmed = GuildRegistrationStep::Confirmed {
        agent_ref: "$agent_ref".into(),
    };
    assert_eq!(store.settle(&claimed, &confirmed).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_str("agent_ref").ok(), Some("$agent_ref"));
    assert_eq!(stored.get_bool("confirmed").ok(), Some(true));
    assert!(about(from_now(&stored, "confirmed_at"), 0));
    assert!(about(from_now(&stored, "due_at"), REFRESH_SECONDS));
    assert!(from_now(&stored, "lease_until") <= 0);
    let read = store.get(&a).await.unwrap().unwrap();
    assert_eq!(read.told, Some(PAUSED));
    assert_eq!(read.agent_ref.as_deref(), Some("$agent_ref"));
    assert!(read.confirmed && !read.stale && read.claim == 1);
    // Not due again for a day.
    assert_eq!(store.claim().await, Ok(None));

    // Made due early, it is taken up, and its confirmation is not stale.
    store.hasten(&a).await.unwrap();
    let claimed = store.claim().await.unwrap().unwrap();
    assert!(claimed.confirmed && !claimed.stale);
    let unchanged = GuildRegistrationStep::Unchanged;
    assert_eq!(store.settle(&claimed, &unchanged).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    // Due a day after it was confirmed, not a day after this look.
    let confirmed_at = stored
        .get_datetime("confirmed_at")
        .unwrap()
        .timestamp_millis();
    let due_at = stored.get_datetime("due_at").unwrap().timestamp_millis();
    assert_eq!(due_at - confirmed_at, 24 * HOUR_MILLIS);

    // A day on, the same record is claimed as stale.
    let day_ago = doc! {"confirmed_at":ago(24 * HOUR_MILLIS),"due_at":ago(0)};
    rewrite(&database, "gsh_a", doc! {"$set":day_ago}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert!(claimed.confirmed && claimed.stale);

    // The workspace refuses: the reason and the count are kept, and the
    // record is due when it was said to be.
    let refused = GuildRegistrationStep::Failed {
        refusal: Some(GuildListingRefusal::WorkspaceStopped),
        again_in: Duration::from_secs(600),
    };
    assert_eq!(store.settle(&claimed, &refused).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_str("refusal").ok(), Some("workspace_stopped"));
    assert_eq!(stored.get_i64("attempts").ok(), Some(1));
    assert!(about(from_now(&stored, "due_at"), 600));
    let read = store.get(&a).await.unwrap().unwrap();
    assert_eq!(read.refusal, Some(GuildListingRefusal::WorkspaceStopped));
    assert_eq!(read.attempts, 1);
    // A record waiting out a failure keeps its time.
    store.hasten(&a).await.unwrap();
    assert_eq!(store.claim().await, Ok(None));

    // Unanswered next time: no reason is kept, and the count goes on.
    rewrite(&database, "gsh_a", doc! {"$set":{"due_at":ago(0)}}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    let unanswered = GuildRegistrationStep::Failed {
        refusal: None,
        again_in: Duration::from_secs(10),
    };
    assert_eq!(store.settle(&claimed, &unanswered).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(!stored.contains_key("refusal"));
    assert_eq!(stored.get_i64("attempts").ok(), Some(2));
    assert!(about(from_now(&stored, "due_at"), 10));

    // Nothing may be told for a while.
    rewrite(&database, "gsh_a", doc! {"$set":{"due_at":ago(0)}}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    let waiting = GuildRegistrationStep::Waiting(Duration::from_secs(30));
    assert_eq!(store.settle(&claimed, &waiting).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(about(from_now(&stored, "due_at"), 30));
    assert_eq!(stored.get_i64("attempts").ok(), Some(2));

    // Setting out to take the share back starts the time the record is
    // kept at most, once: trying again does not move it.
    rewrite(&database, "gsh_a", doc! {"$set":{"due_at":ago(0)}}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(
        store.intend(&claimed, &GuildTold::Withdrawn).await,
        Ok(true)
    );
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_str("told").ok(), Some("withdrawn"));
    assert!(!stored.contains_key("availability"));
    assert_eq!(stored.get_bool("confirmed").ok(), Some(false));
    assert!(about(
        from_now(&stored, "expire_at"),
        WITHDRAWAL_KEPT_SECONDS
    ));
    let read = store.get(&a).await.unwrap().unwrap();
    assert_eq!(read.told, Some(GuildTold::Withdrawn));
    let earlier = doc! {"expire_at":ago(-HOUR_MILLIS)};
    rewrite(&database, "gsh_a", doc! {"$set":earlier}).await;
    assert_eq!(
        store.intend(&claimed, &GuildTold::Withdrawn).await,
        Ok(true)
    );
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(about(from_now(&stored, "expire_at"), 3600));
    // Given again, the share is listed again and its record is kept.
    assert_eq!(store.intend(&claimed, &PAUSED).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(!stored.contains_key("expire_at"));
    assert_eq!(stored.get_str("availability").ok(), Some("paused"));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_this_version_cannot_read_is_passed_over() {
    let (database, store) = migrated().await;
    for id in ["gsh_a", "gsh_b", "gsh_c"] {
        store.enroll(&share(id), WORKSPACE).await.unwrap();
    }
    // Written by a version that knows more, or not as any version writes.
    let later = doc! {"$set":{"due_at":ago(9000),"told_by":"a later version"}};
    rewrite(&database, "gsh_a", later).await;
    let open = doc! {"$set":{"due_at":ago(8000),"told":"listed","availability":"active"}};
    rewrite(&database, "gsh_b", open).await;
    rewrite(&database, "gsh_c", doc! {"$set":{"due_at":ago(1000)}}).await;

    // The one after them is reached in the same claim.
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, share("gsh_c"));
    assert_eq!(store.claim().await, Ok(None));
    for id in ["gsh_a", "gsh_b"] {
        // Left as it was, and looked at again in a while.
        let stored = row(&database, id).await.unwrap();
        assert!(about(from_now(&stored, "due_at"), 600));
        assert!(from_now(&stored, "lease_until") <= 0);
        assert_eq!(stored.get_i64("claim").ok(), Some(1));
        // Read on its own it is not taken for anything.
        assert_eq!(
            store.get(&share(id)).await,
            Err(GuildShareError::Unavailable)
        );
    }
    let kept = row(&database, "gsh_a").await.unwrap();
    assert_eq!(kept.get_str("told_by").ok(), Some("a later version"));
    // Its share still reads as having a record: no second one is made.
    assert_eq!(
        store.enrolled(&[share("gsh_a")]).await,
        Ok(vec![share("gsh_a")])
    );
    database.drop().await.unwrap();
}

/// What the transaction that erases shares with their owner's account
/// does to their records.
async fn erased(database: &Database, shares: &[&str]) {
    let ids: Vec<Bson> = shares.iter().map(|share| Bson::from(*share)).collect();
    let mut session = database.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    shares_erased(database, &mut session, &ids).await.unwrap();
    session.commit_transaction().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_is_not_kept_for_ever_on_the_strength_of_nothing() {
    let (database, store) = migrated().await;
    let a = share("gsh_a");
    // A record the workspace was told nothing of has a time to go by from
    // the start, which ends when the share sets out to be listed.
    store.enroll(&a, WORKSPACE).await.unwrap();
    let fresh = row(&database, "gsh_a").await.unwrap();
    assert!(about(
        from_now(&fresh, "expire_at"),
        WITHDRAWAL_KEPT_SECONDS
    ));
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(store.intend(&claimed, &PAUSED).await, Ok(true));
    let confirmed = GuildRegistrationStep::Confirmed {
        agent_ref: "agt_guild".into(),
    };
    assert_eq!(store.settle(&claimed, &confirmed).await, Ok(true));
    let listed = row(&database, "gsh_a").await.unwrap();
    assert!(!listed.contains_key("expire_at"));
    assert!(about(from_now(&listed, "due_at"), REFRESH_SECONDS));

    // The share is erased with its owner's account, and with it one the
    // workspace was never told of: that one gets no record.
    erased(&database, &["gsh_a", "gsh_b"]).await;
    assert_eq!(row(&database, "gsh_b").await, None);
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_bool("share_erased").ok(), Some(true));
    assert!(about(
        from_now(&stored, "expire_at"),
        WITHDRAWAL_KEPT_SECONDS
    ));
    // It is due at once, and reads as it did.
    assert!(from_now(&stored, "due_at") <= 0);
    let read = store.get(&a).await.unwrap().unwrap();
    assert!(read.confirmed && read.told == Some(PAUSED));

    // What was read of the share before then lists nothing: setting out
    // to list is refused, and the time stays.
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(store.intend(&claimed, &PAUSED).await, Ok(false));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(stored.contains_key("expire_at"));
    assert_eq!(stored.get_bool("confirmed").ok(), Some(true));

    // Taking it back is recorded and does not move a time that is
    // running. Nor does erasing again, which also leaves a record that is
    // waiting out a failure its turn.
    let sooner = doc! {"expire_at":ago(-HOUR_MILLIS)};
    rewrite(&database, "gsh_a", doc! {"$set":sooner}).await;
    assert_eq!(
        store.intend(&claimed, &GuildTold::Withdrawn).await,
        Ok(true)
    );
    let unanswered = GuildRegistrationStep::Failed {
        refusal: None,
        again_in: Duration::from_secs(600),
    };
    assert_eq!(store.settle(&claimed, &unanswered).await, Ok(true));
    erased(&database, &["gsh_a"]).await;
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_str("told").ok(), Some("withdrawn"));
    assert!(about(from_now(&stored, "expire_at"), 3600));
    assert!(about(from_now(&stored, "due_at"), 600));
    database.drop().await.unwrap();
}

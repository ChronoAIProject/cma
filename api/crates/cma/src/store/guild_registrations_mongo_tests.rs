//! Runs against a disposable replica set: a claim is what keeps two
//! replicas from telling a workspace the same thing twice.
use super::*;
use crate::store::migrations::guild_registrations as schema;
use cma_trigger::guild_shares::work::{
    GuildListed, GuildRoster, COOL_SECONDS, LONGEST_COOL_SECONDS, SWEEP_CLAIM_SECONDS,
    SWEEP_SECONDS,
};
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
        told_values: false,
        confirmed: false,
        stale: false,
        attempts: 0,
        refusal: None,
        cooling: None,
        hints: 0,
        heeded: 0,
        reconnected: false,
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
        look_again: None,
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
        look_again: None,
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
    let unchanged = GuildRegistrationStep::Unchanged { look_again: None };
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
    let open = doc! {"$set":{"due_at":ago(8000),"told":"listed","availability":"choosy"}};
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
        look_again: None,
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

const ACTIVE: GuildTold = GuildTold::Listed {
    availability: GuildAvailability::Active,
};
const UNCHANGED: GuildRegistrationStep = GuildRegistrationStep::Unchanged { look_again: None };

/// A share whose workspace was told that it takes work, under `agent_ref`.
async fn listed(store: &MongoGuildRegistrationStore, id: &str, workspace: &str, agent_ref: &str) {
    store.enroll(&share(id), workspace).await.unwrap();
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, share(id));
    assert_eq!(store.intend(&claimed, &ACTIVE).await, Ok(true));
    let confirmed = GuildRegistrationStep::Confirmed {
        agent_ref: agent_ref.into(),
        look_again: None,
    };
    assert_eq!(store.settle(&claimed, &confirmed).await, Ok(true));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_workspaces_open_work_is_looked_for_every_half_hour_where_a_share_takes_work() {
    let (database, one) = migrated().await;
    let two = MongoGuildRegistrationStore::handles(&database);
    let a = share("gsh_a");

    // A share that is listed and takes no work has nothing looked for.
    one.enroll(&a, WORKSPACE).await.unwrap();
    let claimed = one.claim().await.unwrap().unwrap();
    assert_eq!(one.intend(&claimed, &PAUSED).await, Ok(true));
    let confirmed = GuildRegistrationStep::Confirmed {
        agent_ref: "agt_a".into(),
        look_again: None,
    };
    assert_eq!(one.settle(&claimed, &confirmed).await, Ok(true));
    assert_eq!(one.sweep().await, Ok(None));
    assert_eq!(one.listed(WORKSPACE).await, Ok(vec![]));

    listed(&one, "gsh_b", WORKSPACE, "agt_b").await;
    listed(&one, "gsh_c", WORKSPACE, "agt_c").await;
    listed(&one, "gsh_d", "gws_beta", "agt_d").await;
    // What a workspace's work may be offered to: the shares it was told
    // take work, by its own ids for them.
    let mut found = one.listed(WORKSPACE).await.unwrap();
    found.sort_by(|one, other| one.share_id.as_str().cmp(other.share_id.as_str()));
    let of = |id: &str, agent_ref: &str| GuildListed {
        share_id: share(id),
        agent_ref: agent_ref.into(),
        cooling: false,
    };
    assert_eq!(found, [of("gsh_b", "agt_b"), of("gsh_c", "agt_c")]);

    // Each workspace is due at once, and is looked at once: every record
    // of it is marked, whichever of them was found.
    let mut due = vec![one.sweep().await.unwrap(), two.sweep().await.unwrap()];
    due.sort();
    assert_eq!(
        due,
        [Some(WORKSPACE.to_owned()), Some("gws_beta".to_owned())]
    );
    assert_eq!(one.sweep().await, Ok(None));
    for id in ["gsh_a", "gsh_b", "gsh_c"] {
        let stored = row(&database, id).await.unwrap();
        assert!(about(from_now(&stored, "sweep_due"), SWEEP_CLAIM_SECONDS));
    }

    // Looked at, it is due again in half an hour.
    one.swept(WORKSPACE).await.unwrap();
    for id in ["gsh_b", "gsh_c"] {
        let stored = row(&database, id).await.unwrap();
        assert!(about(from_now(&stored, "sweep_due"), SWEEP_SECONDS));
    }
    let elsewhere = row(&database, "gsh_d").await.unwrap();
    assert!(about(
        from_now(&elsewhere, "sweep_due"),
        SWEEP_CLAIM_SECONDS
    ));
    assert_eq!(two.sweep().await, Ok(None));

    // A share that can take work again has it looked for at once.
    one.look(WORKSPACE).await.unwrap();
    assert_eq!(two.sweep().await, Ok(Some(WORKSPACE.to_owned())));
    assert_eq!(one.sweep().await, Ok(None));
    // None of this is part of telling the workspace: the records keep
    // their claims and their times.
    let stored = row(&database, "gsh_b").await.unwrap();
    assert_eq!(stored.get_i64("claim").ok(), Some(1));
    assert!(about(from_now(&stored, "due_at"), REFRESH_SECONDS));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_share_that_could_not_start_work_waits_longer_each_time_and_once_for_each_piece() {
    let (database, store) = migrated().await;
    let b = share("gsh_b");
    listed(&store, "gsh_b", WORKSPACE, "agt_b").await;
    let cooled = |stored: &Document| {
        let step = stored.get_i64("cool_step").unwrap();
        (from_now(stored, "cool_until"), step)
    };

    // A replica is telling the workspace of the share when work it took
    // could not start.
    store.hasten(&b).await.unwrap();
    let working = store.claim().await.unwrap().unwrap();
    assert_eq!(working.cooling, None);
    store.cool(&b, "run_1").await.unwrap();
    let stored = row(&database, "gsh_b").await.unwrap();
    let (left, step) = cooled(&stored);
    assert!(about(left, COOL_SECONDS) && step == 1);
    assert_eq!(stored.get_str("cooled_for").ok(), Some("run_1"));
    // What that replica still writes is refused, and the record is due
    // at once: the workspace is to hear that the share takes no work.
    assert_eq!(store.settle(&working, &UNCHANGED).await, Ok(false));
    let claimed = store.claim().await.unwrap().unwrap();
    let left = claimed.cooling.unwrap().as_secs();
    assert!((COOL_SECONDS - 30..=COOL_SECONDS).contains(&left));
    let read = store.get(&b).await.unwrap().unwrap();
    assert!(read.cooling.is_some());
    assert!(store.listed(WORKSPACE).await.unwrap()[0].cooling);
    assert_eq!(store.settle(&claimed, &UNCHANGED).await, Ok(true));

    // The same work is counted once, whoever says so again.
    let before = row(&database, "gsh_b").await.unwrap();
    store.cool(&b, "run_1").await.unwrap();
    assert_eq!(row(&database, "gsh_b").await.unwrap(), before);
    // Other work that could not start either makes the wait longer.
    store.cool(&b, "run_2").await.unwrap();
    let (left, step) = cooled(&row(&database, "gsh_b").await.unwrap());
    assert!(about(left, 2 * COOL_SECONDS) && step == 2);
    // Up to an hour, however often.
    rewrite(&database, "gsh_b", doc! {"$set":{"cool_step":40_i64}}).await;
    store.cool(&b, "run_3").await.unwrap();
    let (left, step) = cooled(&row(&database, "gsh_b").await.unwrap());
    assert!(about(left, LONGEST_COOL_SECONDS) && step == 8);

    // Work that began ends the run of them: the next wait is the first.
    store.warmed(&b).await.unwrap();
    let stored = row(&database, "gsh_b").await.unwrap();
    assert_eq!(stored.get_i64("cool_step").ok(), Some(0));
    assert!(about(from_now(&stored, "cool_until"), LONGEST_COOL_SECONDS));
    store.cool(&b, "run_4").await.unwrap();
    let (left, step) = cooled(&row(&database, "gsh_b").await.unwrap());
    assert!(about(left, COOL_SECONDS) && step == 1);
    // A wait that is over says nothing.
    rewrite(&database, "gsh_b", doc! {"$set":{"cool_until":ago(1000)}}).await;
    assert_eq!(store.get(&b).await.unwrap().unwrap().cooling, None);
    assert!(!store.listed(WORKSPACE).await.unwrap()[0].cooling);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn what_a_workspace_said_changed_is_looked_into_and_not_lost_to_a_round_under_way() {
    let (database, store) = migrated().await;
    let (b, c) = (share("gsh_b"), share("gsh_c"));
    listed(&store, "gsh_b", WORKSPACE, "agt_b").await;
    listed(&store, "gsh_c", WORKSPACE, "agt_c").await;
    // Another workspace's Agent that happens to go by the same id.
    listed(&store, "gsh_d", "gws_beta", "agt_b").await;
    assert_eq!(store.claim().await, Ok(None));
    // Each workspace's open work was looked for a moment ago.
    while let Some(workspace) = store.sweep().await.unwrap() {
        store.swept(&workspace).await.unwrap();
    }

    // The workspace says that its Agent changed. That share's record is
    // due at once, and no other.
    store.question(WORKSPACE, "agt_b").await.unwrap();
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, b);
    assert!(claimed.questioned() && !claimed.reconnected);
    assert_eq!(store.claim().await, Ok(None));
    // It says so again while that is looked into. The round's writes
    // stand, and the record is due again at once.
    store.question(WORKSPACE, "agt_b").await.unwrap();
    assert_eq!(store.settle(&claimed, &UNCHANGED).await, Ok(true));
    let again = store.claim().await.unwrap().unwrap();
    assert!(again.questioned());
    assert_eq!(store.settle(&again, &UNCHANGED).await, Ok(true));
    assert_eq!(store.claim().await, Ok(None));
    let stored = row(&database, "gsh_b").await.unwrap();
    assert_eq!(stored.get_i64("hints").ok(), Some(2));
    assert_eq!(stored.get_i64("heeded").ok(), Some(2));
    assert!(!store.get(&b).await.unwrap().unwrap().questioned());

    // It says that this service was away and is back: every record of
    // the workspace is due, whoever was working on one, and its open
    // work is looked for.
    store.hasten(&c).await.unwrap();
    let working = store.claim().await.unwrap().unwrap();
    assert_eq!(working.share_id, c);
    store.recheck(WORKSPACE, true).await.unwrap();
    assert_eq!(store.settle(&working, &UNCHANGED).await, Ok(false));
    assert_eq!(store.sweep().await, Ok(Some(WORKSPACE.to_owned())));
    let mut due = Vec::new();
    while let Some(claimed) = store.claim().await.unwrap() {
        assert!(claimed.reconnected);
        // Told that the listing stands, the record says no more of it.
        assert_eq!(store.settle(&claimed, &UNCHANGED).await, Ok(true));
        due.push(claimed.share_id.clone());
    }
    due.sort_by(|one, other| one.as_str().cmp(other.as_str()));
    assert_eq!(due, [b.clone(), c.clone()]);
    let stored = row(&database, "gsh_c").await.unwrap();
    assert!(!stored.contains_key("reconnected"));
    let elsewhere = row(&database, "gsh_d").await.unwrap();
    assert!(!elsewhere.contains_key("reconnected") && !elsewhere.contains_key("hints"));
    assert_eq!(elsewhere.get_i64("claim").ok(), Some(1));
    // A stop that was lifted has the records looked at without that.
    store.recheck(WORKSPACE, false).await.unwrap();
    let claimed = store.claim().await.unwrap().unwrap();
    assert!(!claimed.reconnected);
    while let Some(other) = store.claim().await.unwrap() {
        assert_eq!(store.settle(&other, &UNCHANGED).await, Ok(true));
    }

    // A refusal waits no longer once the listing is confirmed, and a
    // listing that is to be looked at sooner than in a day is.
    let refused = GuildRegistrationStep::Failed {
        refusal: Some(GuildListingRefusal::NotConnected),
        again_in: Duration::ZERO,
    };
    assert_eq!(store.settle(&claimed, &refused).await, Ok(true));
    let first = claimed.share_id.clone();
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, first);
    assert_eq!(claimed.refusal, Some(GuildListingRefusal::NotConnected));
    let soon = GuildRegistrationStep::Unchanged {
        look_again: Some(Duration::from_secs(600)),
    };
    assert_eq!(store.settle(&claimed, &soon).await, Ok(true));
    let id = claimed.share_id.as_str().to_owned();
    let stored = row(&database, &id).await.unwrap();
    assert!(about(from_now(&stored, "due_at"), 600));
    assert_eq!(stored.get_i64("attempts").ok(), Some(0));
    assert!(!stored.contains_key("refusal"));

    // Set out to be taken back, a share is known by no id any more: what
    // is said of the Agent it was listed as is nothing to it.
    rewrite(&database, &id, doc! {"$set":{"due_at":ago(0)}}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert!(claimed.agent_ref.is_some());
    let withdrawn = GuildTold::Withdrawn;
    assert_eq!(store.intend(&claimed, &withdrawn).await, Ok(true));
    let read = store.get(&claimed.share_id).await.unwrap().unwrap();
    assert_eq!((read.agent_ref, read.told), (None, Some(withdrawn)));
    let before = row(&database, &id).await.unwrap();
    let was = claimed.agent_ref.as_deref().unwrap();
    store.question(WORKSPACE, was).await.unwrap();
    assert_eq!(row(&database, &id).await.unwrap(), before);
    database.drop().await.unwrap();
}

#[path = "guild_registration_values_mongo_tests.rs"]
mod values;

//! Runs against a disposable replica set: a claim is what keeps two
//! replicas from asking a workspace for the same work twice.
use super::*;
use crate::store::migrations::guild_runs as schema;

const WORKSPACE: &str = "gws_alpha";
const HOUR_MILLIS: i64 = 3_600_000;

async fn database() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    client.database(&format!("cma_guild_runs_{}", uuid::Uuid::new_v4().simple()))
}

async fn migrated() -> (Database, MongoGuildRunStore) {
    let database = database().await;
    crate::store::prepare_guild_runs_for_test(&database).await;
    let store = MongoGuildRunStore::handles(&database);
    (database, store)
}

fn work(share: &str) -> GuildRunOpening {
    GuildRunOpening {
        share_id: GuildShareId(share.into()),
        guild_workspace_id: WORKSPACE.into(),
        agent_ref: format!("agt_{share}"),
        work_item_id: format!("wrk_{share}"),
        ask_key: format!("ask-{share}"),
    }
}

fn hold() -> GuildRunHold {
    GuildRunHold {
        run_id: "run_one".into(),
        fence: 7,
    }
}

async fn row(database: &Database, id: &str) -> Option<Document> {
    let rows = database.collection::<Document>(COLLECTION);
    rows.find_one(doc! {"_id":id}).await.unwrap()
}

/// Rewrites a record the way time passing would.
async fn rewrite(database: &Database, id: &str, set: Document) {
    let rows = database.collection::<Document>(COLLECTION);
    let written = rows.update_one(doc! {"_id":id}, doc! {"$set":set}).await;
    assert_eq!(written.unwrap().matched_count, 1);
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
    const UNMIGRATED: Result<(), &str> = Err("guild run schema must be migrated");
    assert_eq!(ready(&database).await, UNMIGRATED);
    let pending = schema::inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 3);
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
    const UNPRIVILEGED: Result<(), &str> = Err("guild run authority is incomplete");
    assert_eq!(ready(&database).await, UNPRIVILEGED);

    // An index nobody declared is drift, and serving stops for it.
    database
        .run_command(doc! {"createIndexes": COLLECTION,
        "indexes": [{"name": "unexpected", "key": {"phase": 1}}]})
        .await
        .unwrap();
    const DRIFT: Result<(), &str> = Err("guild run index drift");
    assert_eq!(ready(&database).await, DRIFT);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_share_holds_one_piece_of_work_and_one_replica_works_on_it_at_a_time() {
    let (database, one) = migrated().await;
    let two = MongoGuildRunStore::handles(&database);
    let first = work("gsh_a");
    let share = first.share_id.clone();
    assert_eq!(one.claim().await, Ok(None));
    assert_eq!(one.get(&share).await, Ok(None));

    // Two replicas hear of work for the same share at once, and of
    // different work. One of them records it and the other is told so.
    let mut other = work("gsh_a");
    other.work_item_id = "wrk_other".into();
    other.ask_key = "ask-other".into();
    let (a, b) = tokio::join!(one.open(&first), two.open(&other));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(a != b, "exactly one of two openings is recorded");
    let rows = database.collection::<Document>(COLLECTION);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
    let recorded = if a { &first } else { &other };
    let fresh = one.get(&share).await.unwrap().unwrap();
    assert_eq!(fresh.work_item_id, recorded.work_item_id);
    assert_eq!(fresh.ask_key, recorded.ask_key);
    assert_eq!(fresh.agent_ref, recorded.agent_ref);
    assert_eq!(fresh.guild_workspace_id, WORKSPACE);
    assert_eq!((fresh.phase, fresh.claim), (GuildRunPhase::Claiming, 0));
    assert_eq!((&fresh.hold, &fresh.ending), (&None, &None));
    assert_eq!((fresh.taken_at, fresh.keep_due), (None, None));
    assert_eq!(fresh.attempts, 0);
    // Whatever is offered next, the share has its work.
    assert_eq!(one.open(&work("gsh_a")).await, Ok(false));

    // It is due at once, and to one replica.
    let (a, b) = tokio::join!(one.claim(), two.claim());
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(a.is_some() != b.is_some(), "exactly one replica claims it");
    let claimed = a.or(b).unwrap();
    assert_eq!(claimed.claim, 1);
    assert_eq!(two.claim().await, Ok(None));

    // The claim runs out: the replica was lost. The next claim is another
    // one, and what the first still tries to write is refused.
    rewrite(&database, "gsh_a", doc! {"lease_until":ago(1_000)}).await;
    let again = two.claim().await.unwrap().unwrap();
    assert_eq!(again.claim, 2);
    let taken = GuildRunChange::Taken(hold());
    assert_eq!(one.change(&claimed, &taken).await, Ok(false));
    assert_eq!(one.rest(&claimed, Duration::ZERO, true).await, Ok(false));
    assert_eq!(one.close(&claimed).await, Ok(false));
    let untouched = two.get(&share).await.unwrap().unwrap();
    assert_eq!(
        (untouched.phase, untouched.attempts),
        (GuildRunPhase::Claiming, 0)
    );

    // Under the claim that stands, the record is written and removed.
    assert_eq!(two.change(&again, &taken).await, Ok(true));
    assert_eq!(two.close(&again).await, Ok(true));
    assert_eq!(two.close(&again).await, Ok(false));
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);
    // And the share may take work again.
    assert_eq!(one.open(&first).await, Ok(true));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_reads_back_as_each_change_leaves_it() {
    let (database, store) = migrated().await;
    let opening = work("gsh_a");
    let share = opening.share_id.clone();
    assert_eq!(store.open(&opening).await, Ok(true));
    // Opened some time before any replica got to it. What the workspace
    // waits from is counted from the first claim, on the server's clock.
    let long_ago = ago(HOUR_MILLIS);
    rewrite(
        &database,
        "gsh_a",
        doc! {"asked_at":long_ago,"held_from":long_ago},
    )
    .await;
    let mut claimed = store.claim().await.unwrap().unwrap();
    let server = database.run_command(doc! {"hello":1}).await.unwrap();
    let server = server.get_datetime("localTime").unwrap().timestamp_millis() / 1000;
    let server = u64::try_from(server).unwrap();
    assert!(claimed.now <= server && server - claimed.now <= 30);
    assert_eq!(
        (claimed.asked_at, claimed.held_from),
        (claimed.now, claimed.now)
    );
    assert_eq!(store.get(&share).await, Ok(Some(claimed.clone())));

    let tokens = Some(GuildTokens {
        input: 1_200,
        output: 340,
    });
    let ending = |key: &str, end: GuildRunEnd, tokens| GuildRunEnding {
        key: key.into(),
        end,
        tokens,
    };
    let given_back = GuildRunEnd::GivenBack {
        why: "not_started".into(),
        counts: false,
    };
    let failed = GuildRunEnd::Failed {
        code: "turn_failed".into(),
        again: true,
    };
    let changes = [
        GuildRunChange::Taken(hold()),
        GuildRunChange::CanWait,
        GuildRunChange::Kept,
        GuildRunChange::Unkept,
        GuildRunChange::Kept,
        GuildRunChange::Finishing(ending(
            "end-1",
            GuildRunEnd::Done { withheld: false },
            tokens,
        )),
        GuildRunChange::Finishing(ending("end-2", GuildRunEnd::Done { withheld: true }, None)),
        GuildRunChange::Finishing(ending("end-3", given_back, None)),
        GuildRunChange::Finishing(ending("end-4", failed, tokens)),
        GuildRunChange::Finishing(ending("end-5", GuildRunEnd::Waiting, None)),
        GuildRunChange::Finishing(ending("end-6", GuildRunEnd::WaitingForWork, tokens)),
        // The workspace is told that the work is held until it has heard
        // the ending.
        GuildRunChange::Kept,
        GuildRunChange::Unkept,
    ];
    for change in &changes {
        // A try the workspace did not answer is counted, and any answer
        // starts the count again.
        assert_eq!(store.rest(&claimed, Duration::ZERO, true).await, Ok(true));
        let counted = store.get(&share).await.unwrap().unwrap();
        assert_eq!(counted.attempts, 1);
        claimed = store.claim().await.unwrap().unwrap();
        assert_eq!(claimed.attempts, 1);

        assert_eq!(store.change(&claimed, change).await, Ok(true), "{change:?}");
        let expected = claimed.with(change);
        assert_eq!(
            store.get(&share).await,
            Ok(Some(expected.clone())),
            "{change:?}"
        );
        claimed = expected;
    }
    assert_eq!(claimed.phase, GuildRunPhase::Finishing);
    assert_eq!(claimed.hold, Some(hold()));
    assert!(claimed.can_wait);
    assert_eq!(claimed.keep_due, None);
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(!stored.contains_key("keep_due"));

    // Taken back instead: the workspace is told nothing more.
    assert_eq!(store.close(&claimed).await, Ok(true));
    assert_eq!(store.open(&opening).await, Ok(true));
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(
        store.change(&claimed, &GuildRunChange::Taken(hold())).await,
        Ok(true)
    );
    let held = claimed.with(&GuildRunChange::Taken(hold()));
    assert_eq!(held.keep_due, Some(held.held_from + 100));
    assert_eq!(store.change(&held, &GuildRunChange::Lost).await, Ok(true));
    let lost = store.get(&share).await.unwrap().unwrap();
    assert_eq!(lost, held.with(&GuildRunChange::Lost));
    assert_eq!((lost.phase, lost.keep_due), (GuildRunPhase::Lost, None));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_rests_until_it_is_due_and_is_taken_up_in_the_order_it_fell_due() {
    let (database, store) = migrated().await;
    for share in ["gsh_a", "gsh_b", "gsh_c"] {
        assert_eq!(store.open(&work(share)).await, Ok(true));
    }
    let mut claimed = Vec::new();
    while let Some(next) = store.claim().await.unwrap() {
        claimed.push(next);
    }
    assert_eq!(claimed.len(), 3);
    // Each rests for its own time, and is not found before.
    for (run, seconds) in claimed.iter().zip([3_600, 60, 600]) {
        let rest = Duration::from_secs(seconds);
        assert_eq!(store.rest(run, rest, false).await, Ok(true));
        let stored = row(&database, run.share_id.as_str()).await.unwrap();
        assert!(about(from_now(&stored, "due_at"), seconds));
        assert!(about(from_now(&stored, "lease_until"), 0));
        assert_eq!(stored.get_i64("attempts").ok(), Some(0));
    }
    assert_eq!(store.claim().await, Ok(None));
    // All three fall due. The one that has been due longest is first.
    let due = [("gsh_a", 1_000), ("gsh_b", 3_000), ("gsh_c", 2_000)];
    for (share, millis) in due {
        rewrite(&database, share, doc! {"due_at":ago(millis)}).await;
    }
    let mut order = Vec::new();
    while let Some(next) = store.claim().await.unwrap() {
        assert_eq!(next.claim, 2);
        order.push(next.share_id.to_string());
    }
    assert_eq!(order, ["gsh_b", "gsh_c", "gsh_a"]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_goes_a_fixed_time_after_the_workspace_last_confirmed_work_to_be_done() {
    let (database, store) = migrated().await;
    let opening = work("gsh_a");
    assert_eq!(store.open(&opening).await, Ok(true));
    let kept = |stored: &Document| from_now(stored, "expire_at");
    assert!(about(
        kept(&row(&database, "gsh_a").await.unwrap()),
        RUN_KEPT_SECONDS
    ));
    let soon = || DateTime::from_millis(DateTime::now().timestamp_millis() + HOUR_MILLIS);
    let hour = 3_600;

    // Claiming it, resting it and counting tries leave the time alone.
    rewrite(&database, "gsh_a", doc! {"expire_at":soon()}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(store.rest(&claimed, Duration::ZERO, true).await, Ok(true));
    assert!(about(kept(&row(&database, "gsh_a").await.unwrap()), hour));

    // The workspace gives the work, and later confirms that it is held:
    // each time the record has its full time again.
    let mut claimed = store.claim().await.unwrap().unwrap();
    for change in [GuildRunChange::Taken(hold()), GuildRunChange::Kept] {
        assert_eq!(store.change(&claimed, &change).await, Ok(true));
        assert!(about(
            kept(&row(&database, "gsh_a").await.unwrap()),
            RUN_KEPT_SECONDS
        ));
        claimed = claimed.with(&change);
        rewrite(&database, "gsh_a", doc! {"expire_at":soon()}).await;
    }
    // No longer telling it does not, nor does anything once the ending
    // is decided: the workspace is told that until it has heard, and
    // however long that takes the record does not outlive its time.
    let ending = GuildRunEnding {
        key: "end-1".into(),
        end: GuildRunEnd::Waiting,
        tokens: None,
    };
    let after = [
        GuildRunChange::Unkept,
        GuildRunChange::Finishing(ending.clone()),
        GuildRunChange::Kept,
        GuildRunChange::Finishing(ending),
        GuildRunChange::Unkept,
    ];
    for change in after {
        assert_eq!(store.change(&claimed, &change).await, Ok(true));
        assert!(
            about(kept(&row(&database, "gsh_a").await.unwrap()), hour),
            "{change:?}"
        );
        claimed = claimed.with(&change);
    }
    assert_eq!(store.close(&claimed).await, Ok(true));

    // Nor once the workspace took the work back.
    assert_eq!(store.open(&opening).await, Ok(true));
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(
        store.change(&claimed, &GuildRunChange::Taken(hold())).await,
        Ok(true)
    );
    let held = claimed.with(&GuildRunChange::Taken(hold()));
    assert_eq!(store.change(&held, &GuildRunChange::Lost).await, Ok(true));
    let lost = held.with(&GuildRunChange::Lost);
    rewrite(&database, "gsh_a", doc! {"expire_at":soon()}).await;
    assert_eq!(store.change(&lost, &GuildRunChange::Kept).await, Ok(true));
    assert!(about(kept(&row(&database, "gsh_a").await.unwrap()), hour));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn records_this_version_cannot_read_do_not_keep_later_ones_waiting() {
    let (database, store) = migrated().await;
    let rows = database.collection::<Document>(COLLECTION);
    // Written by a later version, and due long before the one this
    // version can read.
    assert_eq!(store.open(&work("gsh_new_a")).await, Ok(true));
    assert_eq!(store.open(&work("gsh_new_b")).await, Ok(true));
    assert_eq!(store.open(&work("gsh_old")).await, Ok(true));
    rewrite(&database, "gsh_new_a", doc! {"later_field":true}).await;
    rewrite(&database, "gsh_new_b", doc! {"phase":"a_later_phase"}).await;
    rewrite(&database, "gsh_old", doc! {"due_at":DateTime::now()}).await;
    let unreadable = GuildShareId("gsh_new_a".into());
    assert_eq!(
        store.get(&unreadable).await,
        Err(GuildShareError::Unavailable)
    );

    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id.as_str(), "gsh_old");
    assert_eq!(store.claim().await, Ok(None));
    // They are left as they were written, to be looked at again later.
    for share in ["gsh_new_a", "gsh_new_b"] {
        let stored = row(&database, share).await.unwrap();
        assert!(about(from_now(&stored, "due_at"), UNREADABLE_SECONDS));
        assert!(about(from_now(&stored, "lease_until"), 0));
        assert_eq!(stored.get_i64("claim").ok(), Some(1));
    }
    let kept = row(&database, "gsh_new_a").await.unwrap();
    assert_eq!(kept.get_bool("later_field").ok(), Some(true));
    let kept = row(&database, "gsh_new_b").await.unwrap();
    assert_eq!(kept.get_str("phase").ok(), Some("a_later_phase"));
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 3);

    // More of them than one claim passes over: the next claim goes on
    // from where this one stopped.
    for n in 0..UNREADABLE_PASSED + 1 {
        let share = format!("gsh_more_{n}");
        assert_eq!(store.open(&work(&share)).await, Ok(true));
        rewrite(&database, &share, doc! {"later_field":true}).await;
    }
    assert_eq!(store.open(&work("gsh_last")).await, Ok(true));
    rewrite(&database, "gsh_last", doc! {"due_at":DateTime::now()}).await;
    assert_eq!(store.claim().await, Ok(None));
    let reached = store.claim().await.unwrap().unwrap();
    assert_eq!(reached.share_id.as_str(), "gsh_last");
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_that_does_not_hold_together_is_not_read() {
    let (database, store) = migrated().await;
    let opening = work("gsh_a");
    let share = opening.share_id.clone();
    assert_eq!(store.open(&opening).await, Ok(true));
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(
        store.change(&claimed, &GuildRunChange::Taken(hold())).await,
        Ok(true)
    );
    assert!(store.get(&share).await.unwrap().is_some());
    let rows = database.collection::<Document>(COLLECTION);
    let original = row(&database, "gsh_a").await.unwrap();
    let ending = |call: &str| doc! {"key":"end-1","call":call};
    let broken = [
        // Held work has the workspace's names for it, both of them.
        doc! {"$unset":{"run_id":""}},
        doc! {"$unset":{"fence":""}},
        doc! {"$set":{"fence":-1_i64}},
        // Work only asked for has neither.
        doc! {"$set":{"phase":"claiming"}},
        // An ending belongs to the phase that tells it, and is whole.
        doc! {"$set":{"phase":"finishing"}},
        doc! {"$set":{"ending":ending("waiting")}},
        doc! {"$set":{"phase":"finishing","ending":ending("done")}},
        doc! {"$set":{"phase":"finishing","ending":ending("given_back")}},
        doc! {"$set":{"phase":"finishing","ending":ending("something_else")}},
        doc! {"$set":{"phase":"finishing","ending":{"key":"end-1","call":"failed",
        "word":"not a word","again":true}}},
        doc! {"$set":{"phase":"finishing","ending":{"key":"end-1","call":"waiting",
        "input_tokens":5_i64}}},
        doc! {"$set":{"document_schema_version":2_i64}},
        doc! {"$set":{"attempts":-1_i64}},
    ];
    for change in broken {
        rows.update_one(doc! {"_id":"gsh_a"}, change.clone())
            .await
            .unwrap();
        let read = store.get(&share).await;
        assert_eq!(read, Err(GuildShareError::Unavailable), "{change}");
        rows.replace_one(doc! {"_id":"gsh_a"}, original.clone())
            .await
            .unwrap();
    }
    assert!(store.get(&share).await.unwrap().is_some());
    database.drop().await.unwrap();
}

/// Work `share` holds for `workspace`, not due for ten minutes.
async fn holding(store: &MongoGuildRunStore, share: &str, workspace: &str) -> GuildRun {
    let opening = GuildRunOpening {
        guild_workspace_id: workspace.into(),
        ..work(share)
    };
    assert_eq!(store.open(&opening).await, Ok(true));
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, opening.share_id);
    let taken = GuildRunChange::Taken(GuildRunHold {
        run_id: format!("run_{share}"),
        fence: 7,
    });
    assert_eq!(store.change(&claimed, &taken).await, Ok(true));
    let later = Duration::from_secs(600);
    assert_eq!(store.rest(&claimed, later, false).await, Ok(true));
    store.get(&opening.share_id).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn what_a_workspace_says_of_held_work_makes_that_work_due_and_no_other() {
    let (database, store) = migrated().await;
    let held = holding(&store, "gsh_a", WORKSPACE).await;
    holding(&store, "gsh_b", WORKSPACE).await;
    let elsewhere = holding(&store, "gsh_d", "gws_beta").await;
    // Work whose ending the workspace is still to hear, and work it has
    // not given yet.
    let ended = holding(&store, "gsh_c", WORKSPACE).await;
    rewrite(&database, "gsh_c", doc! {"due_at":ago(0)}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    let ending = GuildRunChange::Finishing(GuildRunEnding {
        key: "end-1".into(),
        end: GuildRunEnd::WaitingForWork,
        tokens: None,
    });
    assert_eq!(store.change(&claimed, &ending).await, Ok(true));
    assert_eq!(
        store.rest(&claimed, Duration::from_secs(600), false).await,
        Ok(true)
    );
    assert_eq!(store.open(&work("gsh_e")).await, Ok(true));
    rewrite(&database, "gsh_e", doc! {"due_at":ago(-600_000)}).await;
    let before = |id: &'static str| {
        let database = database.clone();
        async move { row(&database, id).await.unwrap() }
    };
    let untouched = [
        before("gsh_b").await,
        before("gsh_c").await,
        before("gsh_d").await,
        before("gsh_e").await,
    ];
    assert_eq!(store.claim().await, Ok(None));

    // The workspace says that the work moved. It is asked about at once:
    // the record is due, and so is telling the workspace that it is held.
    store.hasten("run_gsh_a").await.unwrap();
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(from_now(&stored, "due_at") <= 0 && from_now(&stored, "keep_due") <= 0);
    assert!(!stored.contains_key("halted"));
    // Work that is ending is not held any more, whatever is said of it,
    // and a name no record holds changes nothing.
    assert_eq!(
        ended.hold.as_ref().map(|hold| hold.run_id.as_str()),
        Some("run_gsh_c")
    );
    store.hasten("run_gsh_c").await.unwrap();
    store.hasten("run_unknown").await.unwrap();
    let after = [
        before("gsh_b").await,
        before("gsh_c").await,
        before("gsh_d").await,
        before("gsh_e").await,
    ];
    assert_eq!(after, untouched);
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, held.share_id);
    assert!(claimed.keep_due.is_some_and(|at| at <= claimed.now) && !claimed.halted);
    assert_eq!(
        store.change(&claimed, &GuildRunChange::Kept).await,
        Ok(true)
    );
    assert_eq!(
        store.rest(&claimed, Duration::from_secs(600), false).await,
        Ok(true)
    );

    // The workspace was stopped. The work held for it is due and marked,
    // and nothing else is: not what is ending, not what was never given,
    // not another workspace's.
    store.halt(WORKSPACE).await.unwrap();
    for id in ["gsh_a", "gsh_b"] {
        let stored = row(&database, id).await.unwrap();
        assert_eq!(stored.get_bool("halted").ok(), Some(true));
        assert!(from_now(&stored, "due_at") <= 0);
    }
    let after = [
        before("gsh_c").await,
        before("gsh_d").await,
        before("gsh_e").await,
    ];
    assert_eq!(after, untouched[1..]);
    assert!(
        !store
            .get(&elsewhere.share_id)
            .await
            .unwrap()
            .unwrap()
            .halted
    );

    // The mark stays through everything the record goes through, and a
    // record of new work starts without it.
    let mut claimed = store.claim().await.unwrap().unwrap();
    assert!(claimed.halted);
    let given_back = GuildRunChange::Finishing(GuildRunEnding {
        key: "end-2".into(),
        end: GuildRunEnd::GivenBack {
            why: "workspace_stopped".into(),
            counts: false,
        },
        tokens: None,
    });
    for change in [GuildRunChange::Kept, GuildRunChange::Unkept, given_back] {
        assert_eq!(store.change(&claimed, &change).await, Ok(true));
        claimed = claimed.with(&change);
        assert!(claimed.halted);
        let share = claimed.share_id.clone();
        assert_eq!(store.get(&share).await, Ok(Some(claimed.clone())));
    }
    assert_eq!(store.close(&claimed).await, Ok(true));
    let share = claimed.share_id.as_str().to_owned();
    let again = holding(&store, &share, WORKSPACE).await;
    assert!(!again.halted);
    database.drop().await.unwrap();
}

fn pending(run: &GuildRun, text: &str) -> GuildQuestion {
    GuildQuestion {
        renew_until: run.held_until(),
        fingerprint: "a".repeat(64),
        state: GuildQuestionState::Pending(text.into()),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_live_hold_reserves_the_literal_question_and_moves_the_claim_and_expiry() {
    let (database, store) = migrated().await;
    let held = holding(&store, "gsh_a", WORKSPACE).await;
    let before = row(&database, "gsh_a").await.unwrap();
    let start = database.run_command(doc! {"hello":1}).await.unwrap();
    let text = "$NOW or $$ROOT?\r\n  Which build — α or β?  ";
    let question = pending(&held, text);
    let reserved = store
        .reserve_question(&held, &question)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reserved.claim, held.claim + 1);
    assert_eq!(reserved.question, Some(question));
    let after = row(&database, "gsh_a").await.unwrap();
    let request = after
        .get_document("question")
        .unwrap()
        .get_document("state")
        .unwrap();
    assert_eq!(
        request.get_str("pending").unwrap().as_bytes(),
        text.as_bytes()
    );
    assert_eq!(
        after.get_i64("claim").unwrap(),
        before.get_i64("claim").unwrap() + 1
    );

    // Both deadlines start at the same server instant. The previous lease
    // had been released and the ordinary record would have lasted a week.
    let lease = after.get_datetime("lease_until").unwrap();
    let expiry = after.get_datetime("expire_at").unwrap();
    assert!(lease > before.get_datetime("lease_until").unwrap());
    assert!(expiry < before.get_datetime("expire_at").unwrap());
    let end = database.run_command(doc! {"hello":1}).await.unwrap();
    let taken = DateTime::from_millis(lease.timestamp_millis() - millis(RUN_CLAIM_SECONDS));
    assert!(start.get_datetime("localTime").unwrap() <= &taken);
    assert!(&taken <= end.get_datetime("localTime").unwrap());
    assert_eq!(
        expiry.timestamp_millis(),
        taken.timestamp_millis() + millis(2 * HOLD_SECONDS)
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn two_reservations_race_and_the_loser_reads_the_winner() {
    let (database, one) = migrated().await;
    let two = MongoGuildRunStore::handles(&database);
    let held = holding(&one, "gsh_a", WORKSPACE).await;
    let first = pending(&held, "Which build?");
    let second = GuildQuestion {
        fingerprint: "b".repeat(64),
        ..pending(&held, "Which branch?")
    };
    let (a, b) = tokio::join!(
        one.reserve_question(&held, &first),
        two.reserve_question(&held, &second)
    );
    let (winner, question, loser) = match (a.unwrap(), b.unwrap()) {
        (Some(winner), None) => (winner, first, two),
        (None, Some(winner)) => (winner, second, one),
        _ => panic!("exactly one reservation must win"),
    };
    assert_eq!(winner.claim, held.claim + 1);
    assert_eq!(winner.question, Some(question));
    assert_eq!(loser.get(&held.share_id).await, Ok(Some(winner)));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn only_the_same_live_hold_without_a_question_can_reserve_one() {
    let (database, store) = migrated().await;
    let rows = database.collection::<Document>(COLLECTION);
    // Change just one field after the caller saw each hold. Backdate
    // held_from on the server so the caller still sees a live hold.
    let existing = doc! {"renew_until":1234_i64,"fingerprint":"b".repeat(64),
    "state":{"posted":"ask_one"}};
    for (id, set) in [
        ("gsh_key", doc! {"ask_key":"other-ask"}),
        ("gsh_run", doc! {"run_id":"run_other"}),
        ("gsh_fence", doc! {"fence":8_i64}),
        ("gsh_halted", doc! {"halted":true}),
        ("gsh_lost", doc! {"phase":"lost"}),
        ("gsh_asked", doc! {"question":existing}),
        (
            "gsh_expired",
            doc! {"held_from":{"$subtract":["$$NOW",millis(HOLD_SECONDS + 1)]}},
        ),
    ] {
        let held = holding(&store, id, WORKSPACE).await;
        let written = rows
            .update_one(doc! {"_id":id}, vec![doc! {"$set":set}])
            .await
            .unwrap();
        assert_eq!(written.modified_count, 1, "{id}");
        let before = row(&database, id).await.unwrap();
        let question = pending(&held, "Which build?");
        assert_eq!(
            store.reserve_question(&held, &question).await,
            Ok(None),
            "{id}"
        );
        assert_eq!(row(&database, id).await.unwrap(), before, "{id}");
    }
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_reservation_fences_the_previous_worker_and_another_opening() {
    let (database, one) = migrated().await;
    let two = MongoGuildRunStore::handles(&database);
    let held = holding(&one, "gsh_a", WORKSPACE).await;
    let question = pending(&held, "Which build?");
    let reserved = two
        .reserve_question(&held, &question)
        .await
        .unwrap()
        .unwrap();
    let other = GuildRun {
        ask_key: "another-opening".into(),
        ..reserved.clone()
    };
    let before = row(&database, "gsh_a").await.unwrap();
    for stale in [&held, &other] {
        assert_eq!(one.change(stale, &GuildRunChange::Lost).await, Ok(false));
        assert_eq!(one.rest(stale, Duration::ZERO, true).await, Ok(false));
        assert_eq!(one.close(stale).await, Ok(false));
        assert_eq!(row(&database, "gsh_a").await.unwrap(), before);
    }
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn another_worker_reads_the_request_its_receipt_and_the_pause_then_closes() {
    let (database, one) = migrated().await;
    let two = MongoGuildRunStore::handles(&database);
    let held = holding(&one, "gsh_a", WORKSPACE).await;
    let text = "Which build should we check?";
    let question = pending(&held, text);
    let reserved = one
        .reserve_question(&held, &question)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(two.get(&held.share_id).await, Ok(Some(reserved.clone())));

    let receipt = GuildRunChange::Question(GuildQuestion {
        state: GuildQuestionState::Posted("ask_one".into()),
        ..question
    });
    assert_eq!(one.change(&reserved, &receipt).await, Ok(true));
    let posted = two.get(&held.share_id).await.unwrap().unwrap();
    assert_eq!(posted, reserved.with(&receipt));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(
        stored
            .get_document("question")
            .unwrap()
            .get_document("state")
            .unwrap(),
        &doc! {"posted":"ask_one"}
    );
    assert!(!stored.to_string().contains(text));
    assert_eq!(
        stored.get_datetime("expire_at").unwrap(),
        &at(reserved.now + 2 * HOLD_SECONDS)
    );

    let pause = GuildRunChange::Finishing(GuildRunEnding {
        key: "pause-one".into(),
        end: GuildRunEnd::WaitingForAnswer {
            ask_id: "ask_one".into(),
        },
        tokens: None,
    });
    assert_eq!(one.change(&posted, &pause).await, Ok(true));
    let paused = two.get(&held.share_id).await.unwrap().unwrap();
    assert_eq!(paused, posted.with(&pause));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(!stored.contains_key("question"));
    assert_eq!(
        stored.get_document("ending").unwrap(),
        &doc! {"key":"pause-one","call":"waiting_for_answer","word":"ask_one"}
    );
    assert_eq!(one.rest(&paused, Duration::ZERO, false).await, Ok(true));
    let recovered = two.claim().await.unwrap().unwrap();
    assert_eq!(recovered.ending, paused.ending);
    assert_eq!(two.close(&recovered).await, Ok(true));
    assert_eq!(one.get(&held.share_id).await, Ok(None));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn an_ordinary_run_keeps_the_old_shape_without_a_question() {
    let (database, store) = migrated().await;
    let opening = work("gsh_a");
    assert_eq!(store.open(&opening).await, Ok(true));
    let opened = row(&database, "gsh_a").await.unwrap();
    assert!(!opened.contains_key("question"));
    let old = store.get(&opening.share_id).await.unwrap().unwrap();
    assert_eq!((old.phase, old.question), (GuildRunPhase::Claiming, None));

    let mut run = store.claim().await.unwrap().unwrap();
    assert!(!row(&database, "gsh_a")
        .await
        .unwrap()
        .contains_key("question"));
    for change in [
        GuildRunChange::Taken(hold()),
        GuildRunChange::Kept,
        GuildRunChange::Finishing(GuildRunEnding {
            key: "end-one".into(),
            end: GuildRunEnd::Done { withheld: false },
            tokens: None,
        }),
    ] {
        assert_eq!(store.change(&run, &change).await, Ok(true));
        run = store.get(&opening.share_id).await.unwrap().unwrap();
        assert_eq!(run.question, None);
        let stored = row(&database, "gsh_a").await.unwrap();
        assert!(!stored.contains_key("question") && !stored.contains_key("can_wait"));
    }
    assert_eq!(store.close(&run).await, Ok(true));
    database.drop().await.unwrap();
}

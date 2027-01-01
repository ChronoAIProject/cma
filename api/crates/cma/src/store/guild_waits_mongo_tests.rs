//! Runs against a disposable replica set: work that waits for access stays
//! apart from the work shares hold, one replica looks at it at a time, and
//! how requests stand is read from the records the owner's answer changes.
use super::*;
use crate::store::{
    agent_access_requests::{document, tests::approved_fixture, AgentAccessNotificationIntent},
    guild_runs::MongoGuildRunStore,
};
use cma_core_store::agent_access_requests::{digest, request_id};
use cma_trigger::guild_shares::{
    launch::{GuildLaunchUseId, GuildLaunchUseState},
    work::{GuildRunOpening, GuildRunStore as _},
    GuildShare,
};
use layer2_core::{sandbox::agent_access_tool::AgentAccessProposal, SubjectId};

const WORKSPACE: &str = "gws_alpha";

async fn migrated() -> (Database, MongoGuildWaitStore) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_guild_waits_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    crate::store::prepare_guild_runs_for_test(&database).await;
    let store = MongoGuildWaitStore::handles(&database);
    (database, store)
}

fn work(run: &str) -> GuildWaitOpening {
    GuildWaitOpening {
        share_id: GuildShareId("gsh_a".into()),
        guild_workspace_id: WORKSPACE.into(),
        agent_ref: "agt_guild_1".into(),
        work_item_id: "wki_1".into(),
        run_id: run.into(),
        requests: vec!["aar_1".into(), "aar_2".into()],
    }
}

/// Makes a wait due, and ends its claim, as time alone would.
async fn due(database: &Database, run: &str) {
    let rows = database.collection::<Document>(COLLECTION);
    let long_ago = DateTime::from_millis(0);
    let set = doc! {"$set":{"due_at":long_ago,"lease_until":long_ago}};
    let written = rows.update_one(doc! {"_id":id(run)}, set).await.unwrap();
    assert_eq!(written.matched_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_wait_is_written_once_and_one_replica_looks_at_it_at_a_time() {
    let (database, one) = migrated().await;
    let two = MongoGuildWaitStore::handles(&database);
    assert_eq!(one.claim().await, Ok(None));
    let mut other = work("run_1");
    other.requests = vec!["aar_9".into()];
    let until = seconds(DateTime::now()).unwrap() + 500_000;
    one.open(&work("run_1"), until).await.unwrap();
    two.open(&other, until + 9).await.unwrap();

    // Read by the attempt that ended with it, and only for its share.
    let share = GuildShareId("gsh_a".into());
    let runs = ["run_0".to_owned(), "run_1".to_owned()];
    let read = two.of(&share, &runs).await.unwrap().unwrap();
    assert_eq!((&read.work, read.claim), (&work("run_1"), 1));
    assert!(read.until == until && read.now.abs_diff(until - 500_000) < 30);
    assert_eq!(two.of(&share, &runs[..1]).await, Ok(None));
    assert_eq!(two.of(&share, &[]).await, Ok(None));
    let stranger = GuildShareId("gsh_b".into());
    assert_eq!(two.of(&stranger, &runs).await, Ok(None));

    let (first, second) = tokio::join!(one.claim(), two.claim());
    let claimed = [first.unwrap(), second.unwrap()];
    let mut claimed = claimed.into_iter().flatten();
    let held = claimed.next().unwrap();
    assert_eq!(claimed.next(), None);
    assert_eq!(
        (&held.work, held.claim, held.refusals),
        (&work("run_1"), 2, 0)
    );
    assert!(held.until == until && held.now.abs_diff(until - 500_000) < 30);
    // Held work goes at its `expire_at`. A wait never goes by itself.
    let rows = database.collection::<Document>(COLLECTION);
    let row = rows.find_one(doc! {"_id":id("run_1")}).await.unwrap();
    assert!(!row.unwrap().contains_key("expire_at"));

    // A claim that was taken over writes nothing any more.
    due(&database, "run_1").await;
    let taken = two.claim().await.unwrap().unwrap();
    assert_eq!(taken.claim, 3);
    one.rest(&held, Duration::from_secs(600), true)
        .await
        .unwrap();
    one.close(&held).await.unwrap();
    two.rest(&taken, Duration::from_secs(600), true)
        .await
        .unwrap();
    assert_eq!(one.claim().await, Ok(None));
    due(&database, "run_1").await;
    let again = one.claim().await.unwrap().unwrap();
    assert_eq!((again.claim, again.refusals), (4, 1));
    one.close(&again).await.unwrap();
    due_gone(&database).await;
    database.drop().await.unwrap();
}

async fn due_gone(database: &Database) {
    let rows = database.collection::<Document>(COLLECTION);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_wait_leaves_its_share_free_and_neither_store_reads_the_other() {
    let (database, waits) = migrated().await;
    let runs = MongoGuildRunStore::handles(&database);
    waits.open(&work("run_1"), 2_000_000_000).await.unwrap();
    assert_eq!(runs.claim().await, Ok(None));
    let next = GuildRunOpening {
        share_id: GuildShareId("gsh_a".into()),
        guild_workspace_id: WORKSPACE.into(),
        agent_ref: "agt_guild_1".into(),
        work_item_id: "wki_2".into(),
        ask_key: "ask-2".into(),
    };
    assert_eq!(runs.open(&next).await, Ok(true));
    let run = runs.claim().await.unwrap().unwrap();
    assert_eq!(run.work_item_id, "wki_2");
    let wait = waits.claim().await.unwrap().unwrap();
    assert_eq!(wait.work, work("run_1"));
    assert_eq!(waits.claim().await, Ok(None));
    // What the workspace says of the attempt changes nothing of the wait.
    runs.hasten("run_1").await.unwrap();
    runs.halt(WORKSPACE).await.unwrap();
    due(&database, "run_1").await;
    assert_eq!(waits.claim().await.unwrap().unwrap().work, work("run_1"));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_process_from_before_waits_only_delays_one() {
    let (database, waits) = migrated().await;
    waits.open(&work("run_1"), 2_000_000_000).await.unwrap();
    let rows = database.collection::<Document>(COLLECTION);
    let row = || async { rows.find_one(doc! {}).await.unwrap().unwrap() };
    let written = row().await;

    // Its claim, and what it does with a document it cannot read, both as
    // they were written.
    let soon = DateTime::from_millis(DateTime::now().timestamp_millis() + 60_000);
    let first = |field: &str| doc! {"$cond":[{"$eq":["$claim",0_i64]},"$$NOW",field]};
    let claimed = rows
        .find_one_and_update(
            doc! {"due_at":{"$lte":soon},"$expr":{"$and":[
            {"$lte":["$due_at","$$NOW"]},{"$lte":["$lease_until","$$NOW"]}]}},
            vec![doc! {"$set":{"lease_until":{"$add":["$$NOW",60_000_i64]},
            "asked_at":first("$asked_at"),"held_from":first("$held_from"),
            "claim":{"$add":["$claim",1_i64]}}}],
        )
        .sort(doc! {"due_at":1})
        .return_document(ReturnDocument::After)
        .await
        .unwrap()
        .unwrap();
    assert!(!rollout_tests::read_before(&claimed));
    assert_eq!(waits.claim().await, Ok(None));
    rows.update_one(
        doc! {"_id":claimed.get_str("_id").unwrap(),"claim":claimed.get_i64("claim").unwrap()},
        vec![doc! {"$set":{"due_at":{"$add":["$$NOW",600_000_i64]},"lease_until":"$$NOW"}}],
    )
    .await
    .unwrap();

    // Nothing but its times and its count of claims is another.
    let mut left = row().await;
    for field in ["due_at", "lease_until", "claim"] {
        left.insert(field, written.get(field).unwrap().clone());
    }
    assert_eq!(left, written);
    assert_eq!(waits.claim().await, Ok(None));
    due(&database, "run_1").await;
    assert_eq!(waits.claim().await.unwrap().unwrap().work, work("run_1"));
    database.drop().await.unwrap();
}

/// The use whose turn made `first`, settled now.
fn used_for(first: &AgentAccessRecord) -> GuildLaunchUse {
    let requester = first.requester.clone();
    GuildLaunchUse {
        use_id: GuildLaunchUseId::generate(),
        owner: requester.owner.clone(),
        grant_id: None,
        share_id: GuildShareId::generate(),
        agent_id: requester.agent_id.clone(),
        use_key: "run_1".into(),
        command_id: None,
        response_id: None,
        turn_sequence: Some(3),
        state: GuildLaunchUseState::Ended,
        refusal: None,
        admitted_at: first.created_at.clone(),
        started_at: None,
        settled_at: Some(layer2_core::now_rfc3339()),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn an_open_request_is_found_behind_any_number_of_newer_ones() {
    let (client, name, store, first) = approved_fixture().await;
    let mut used = used_for(&first);
    let made = layer2_core::seconds_from_rfc3339(&first.created_at).unwrap();
    let later = |seconds: u64| {
        let since = Duration::from_secs(made + seconds);
        layer2_core::rfc3339_at(std::time::UNIX_EPOCH + since)
    };
    used.settled_at = Some(later(100));
    let proposal = AgentAccessProposal {
        retry_of: None,
        request_key: "denied".into(),
        services: vec!["calendar".into()],
        reason: "Read the calendar".into(),
    };
    let requester = first.requester.clone();
    let denied = store.request_agent_access(requester.clone(), proposal);
    let denied = denied.await.unwrap();
    let denied = store
        .deny_agent_access(&requester.owner, &requester.agent_id, &denied.id, "deny")
        .await
        .unwrap();
    // Replacements the owner made for the Agent, and denied requests of
    // the same turn, one of them in the same second and with a lower id.
    // An id comes from the key, and a record with another id is not read.
    let copies = (0..140_u64).map(|at| {
        let mut copy = denied.clone();
        if at % 2 == 1 {
            copy = first.clone();
            // A worker still holds the first one, under the id of that one.
            copy.lease = None;
            copy.scope_mode = AgentAccessScopeMode::Replace {
                expected_services: Vec::new(),
            };
        }
        let mut keys = (0_u64..).map(|n| format!("copy_{at}_{n}")).map(|key| {
            let id = request_id(&requester, &key).unwrap();
            (key, id)
        });
        let (key, id) = keys.find(|(_, id)| at != 0 || *id < first.id).unwrap();
        copy.proposal.request_key = key;
        copy.id = id;
        copy.body_sha256 = digest(&copy.proposal).unwrap();
        copy.created_at = later(at / 2);
        document(&copy).unwrap()
    });
    let rows = &store.agent_access_requests;
    rows.insert_many(copies).await.unwrap();
    let asked = store.asked(&used).await.unwrap();
    assert_eq!(asked.len(), 72);
    let open: Vec<_> = asked.iter().filter(|one| one.open()).collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, first.id);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_turn_answers_for_the_requests_it_made_and_a_share_for_its_own_agent() {
    let (client, name, store, first) = approved_fixture().await;
    crate::store::prepare_guild_shares_for_test(&client.database(&name)).await;
    let requester = first.requester.clone();
    let used = used_for(&first);
    // An approval that is not in place yet is no answer to the Agent.
    let asked = store.asked(&used).await.unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].open() && !asked[0].told);
    assert_eq!(asked[0].services, ["github"]);

    let proposal = AgentAccessProposal {
        retry_of: None,
        request_key: "second".into(),
        services: vec!["calendar".into()],
        reason: "Read the calendar".into(),
    };
    let second = store.request_agent_access(requester.clone(), proposal);
    let second = second.await.unwrap();
    store
        .deny_agent_access(&requester.owner, &requester.agent_id, &second.id, "deny")
        .await
        .unwrap();
    let share = GuildShare::new(
        requester.owner.clone(),
        WORKSPACE.into(),
        requester.agent_id.clone(),
        layer2_core::now_rfc3339(),
    );
    store.guild_shares().insert(&share).await.unwrap();
    let ids = [second.id.clone(), "aar_unknown".into()];
    let stands = store.standing(&share.share_id, &ids).await.unwrap();
    assert_eq!(stands.len(), 1);
    assert_eq!(stands[0].standing, GuildAccessStanding::Denied);
    let made = layer2_core::seconds_from_rfc3339(&second.created_at);
    assert_eq!(Some(stands[0].asked_at), made);
    assert!(!stands[0].told);

    // A turn at work has no end yet and answers for what it made so far.
    let mut working = used.clone();
    working.settled_at = None;
    let made = store.asked(&working).await.unwrap();
    assert_eq!(made.len(), 2);
    assert!(made.iter().any(|one| one.id == first.id && one.open()));
    working.admitted_at = "2099-01-01T00:00:00Z".into();
    assert!(store.asked(&working).await.unwrap().is_empty());
    working.turn_sequence = None;
    assert!(store.asked(&working).await.unwrap().is_empty());

    // Nothing of another turn's time, another owner's, or another Agent's.
    let mut before = used.clone();
    before.settled_at = Some("2020-01-01T00:00:00Z".into());
    assert!(store.asked(&before).await.unwrap().is_empty());
    let mut stranger = used.clone();
    stranger.owner = SubjectId::new("someone-else");
    assert!(store.asked(&stranger).await.unwrap().is_empty());
    let gone = GuildShareId::generate();
    assert!(store.standing(&gone, &ids).await.unwrap().is_empty());
    let other = GuildShare::new(
        requester.owner.clone(),
        "gws_beta".into(),
        AgentId("agt_other".into()),
        layer2_core::now_rfc3339(),
    );
    store.guild_shares().insert(&other).await.unwrap();
    assert!(store
        .standing(&other.share_id, &ids)
        .await
        .unwrap()
        .is_empty());

    // Only the turn that an approval was given to was told of it.
    let mut record = first.clone();
    let turn = record.conversation_sequence.unwrap_or(3);
    let made = record.created_at.clone();
    let within = (made.as_str(), made.as_str());
    assert_eq!(made_by(&record, turn, within), Some(true));
    assert_eq!(
        made_by(&record, turn, (&made, "2020-01-01T00:00:00Z")),
        Some(false)
    );
    assert_eq!(made_by(&record, turn, (&made, "soon")), None);
    record.conversation_sequence = Some(turn);
    assert_eq!(made_by(&record, turn + 1, within), Some(false));
    record.scope_mode = AgentAccessScopeMode::Replace {
        expected_services: Vec::new(),
    };
    assert_eq!(made_by(&record, turn, within), Some(false));
    record.phase = AgentAccessPhase::Succeeded;
    assert!(!standing(record.clone(), Some(turn)).unwrap().told);
    record.progress.notification_intent = Some(AgentAccessNotificationIntent {
        attempt: 0,
        agent_revision: 1,
        target_turn: Some(turn),
        previous_commands: Vec::new(),
    });
    assert!(standing(record.clone(), Some(turn)).unwrap().told);
    assert!(!standing(record.clone(), Some(turn + 1)).unwrap().told);
    record.phase = AgentAccessPhase::Failed;
    let failed = standing(record.clone(), Some(turn)).unwrap();
    assert_eq!(
        (failed.standing, failed.told),
        (GuildAccessStanding::Failed, false)
    );
    record.decision = None;
    let expired = standing(record, Some(turn)).unwrap();
    assert_eq!(expired.standing, GuildAccessStanding::Expired);
    client.database(&name).drop().await.unwrap();
}

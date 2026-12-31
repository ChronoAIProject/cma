use cma_kit_mongo::{
    client_options::{configure_application_pool, configure_readiness_pool},
    diagnostics::{follow_window_contains, Group, Summary, DURATION_BOUNDS_US},
    isolation::{isolated_grants, read_connection_authority},
    migrations::{
        checksum_matches, find_step, manifest_completed, next_fence_matches,
        unsupported_history_filter, Identity, Lease, Ledger, MigrationStep,
    },
    transactions::CommitResolution,
};
use mongodb::{
    bson::{doc, DateTime, Document, Timestamp},
    options::ClientOptions,
    Client, ClientSession,
};
use std::time::Duration;

use super::topology_query::{start_peer, start_peer_with_hello};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    First,
    Second,
    Shadowed,
}

impl MigrationStep for Step {
    const COLLECTION: &'static str = "fixture_migrations";
    const STEPS: &'static [Self] = &[Self::First, Self::Second, Self::Shadowed];
    const IO: Duration = Duration::from_secs(5);

    fn id(self) -> &'static str {
        match self {
            Self::First | Self::Shadowed => "first",
            Self::Second => "second",
        }
    }

    fn checksum(self) -> String {
        match self {
            Self::First => "first-digest",
            Self::Second => "second-digest",
            Self::Shadowed => "later-digest",
        }
        .into()
    }

    fn max_changes(self) -> i64 {
        3
    }

    fn effect_field(self) -> &'static str {
        "created"
    }

    fn validate_identity(_: &str, _: &str) -> Result<(), &'static str> {
        Ok(())
    }

    async fn start_transaction(session: &mut ClientSession) -> mongodb::error::Result<()> {
        session.start_transaction().await
    }

    async fn commit_transaction(
        session: &mut ClientSession,
    ) -> CommitResolution<mongodb::error::Error> {
        match session.commit_transaction().await {
            Ok(()) => CommitResolution::Committed,
            Err(error) if error.contains_label("UnknownTransactionCommitResult") => {
                CommitResolution::Unknown(error)
            }
            Err(error) => panic!("unexpected fixture commit error: {error}"),
        }
    }
}

#[test]
fn registry_and_history_match_exact_material() {
    assert_eq!(find_step::<Step>("first"), Some(Step::First));
    assert_eq!(find_step::<Step>("second"), Some(Step::Second));
    assert_eq!(find_step::<Step>("First"), None);
    assert_eq!(find_step::<Step>("first\n"), None);
    assert!(checksum_matches("first-digest", "first-digest"));
    assert!(!checksum_matches("first-digest ", "first-digest"));
    let expected = doc! {"$or":[
        {"schema":{"$ne":1_i64}}, {"schema":{"$not":{"$type":["int","long"]}}},
        {"schema":{"$type":"array"}}, {"kind":{"$not":{"$type":"string"}}},
        {"kind":{"$type":"array"}}, {"$nor":[
            {"kind":"manifest","_id":"manifest:first","migration":"first","checksum":"first-digest"},
            {"kind":"attempt","migration":"first","checksum":"first-digest"},
            {"kind":"index_abort","_id":"destructive_ddl","migration":"first","checksum":"first-digest"},
            {"kind":"manifest","_id":"manifest:second","migration":"second","checksum":"second-digest"},
            {"kind":"attempt","migration":"second","checksum":"second-digest"},
            {"kind":"index_abort","_id":"destructive_ddl","migration":"second","checksum":"second-digest"},
            {"kind":"manifest","_id":"manifest:first","migration":"first","checksum":"later-digest"},
            {"kind":"attempt","migration":"first","checksum":"later-digest"},
            {"kind":"index_abort","_id":"destructive_ddl","migration":"first","checksum":"later-digest"},
            {"kind":"lease","_id":"runner"},
        ]}
    ]};
    assert_eq!(
        mongodb::bson::serialize_to_vec(&unsupported_history_filter::<Step>()).unwrap(),
        mongodb::bson::serialize_to_vec(&expected).unwrap(),
    );
}

#[test]
fn manifest_requires_the_right_receipt_at_the_right_phase() {
    let mut row =
        doc! {"schema": 1_i64, "kind": "manifest", "migration": "first", "checksum": "digest"};
    assert_eq!(
        manifest_completed(&row, "first", "digest"),
        Err("migration completion malformed")
    );
    row.insert("completed", false);
    assert_eq!(manifest_completed(&row, "first", "digest"), Ok(false));
    row.insert("completion_attempt", "attempt:one");
    assert_eq!(
        manifest_completed(&row, "first", "digest"),
        Err("migration completion receipt missing or premature")
    );
    row.insert("completed", true);
    assert_eq!(manifest_completed(&row, "first", "digest"), Ok(true));
    row.insert("completion_attempt", 1_i64);
    assert_eq!(
        manifest_completed(&row, "first", "digest"),
        Err("migration completion receipt missing or premature")
    );
    assert_eq!(
        manifest_completed(&row, "first", "different"),
        Err("migration manifest checksum or shape drift")
    );
}

#[test]
fn manifest_checks_identity_and_shape_before_completion() {
    let row = doc! {"_id": "manifest:first", "schema": 1_i64, "kind": "manifest",
    "migration": "first", "checksum": "digest"};
    let drift = Err("migration manifest checksum or shape drift");

    assert_eq!(manifest_completed(&row, "second", "digest"), drift);
    assert_eq!(manifest_completed(&row, "first", "Digest"), drift);
    for (key, value) in [
        ("schema", mongodb::bson::Bson::Int32(1)),
        ("kind", "attempt".into()),
        ("migration", 1_i64.into()),
        ("checksum", mongodb::bson::Bson::Null),
        ("unexpected", true.into()),
    ] {
        let mut invalid = row.clone();
        invalid.insert(key, value);
        assert_eq!(manifest_completed(&invalid, "first", "digest"), drift);
        invalid.insert("completed", false);
        assert_eq!(manifest_completed(&invalid, "first", "digest"), drift);
    }
    assert_eq!(
        manifest_completed(&row, "first", "digest"),
        Err("migration completion malformed")
    );
    let mut complete = row;
    complete.insert("completed", true);
    complete.insert("completion_attempt", "attempt:one");
    assert_eq!(manifest_completed(&complete, "first", "digest"), Ok(true));
}

#[test]
fn takeover_requires_an_exact_successor_fence() {
    assert!(next_fence_matches(7, 8));
    assert!(!next_fence_matches(7, 7));
    assert!(!next_fence_matches(7, 9));
    assert!(next_fence_matches(i64::MAX - 1, i64::MAX));
    assert!(!next_fence_matches(i64::MAX, i64::MIN));
}

async fn client(address: std::net::SocketAddr) -> Client {
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    Client::with_options(options).unwrap()
}

fn batch(namespace: &str, rows: Vec<Document>) -> Document {
    doc! {"ok":1, "cursor":{"id":0_i64,"ns":namespace,"firstBatch":rows}}
}

#[tokio::test]
async fn claim_checks_history_barrier_and_manifest_before_writes() {
    let namespace = "fixture.fixture_migrations";
    let empty = batch(namespace, vec![]);
    let history = batch(namespace, vec![doc! {"_id":"unexpected"}]);
    let barrier = batch(
        namespace,
        vec![doc! {
            "_id":"destructive_ddl","schema":1_i64,"kind":"index_abort","migration":"first",
            "checksum":"first-digest","attempt":"attempt:0123456789abcdef0123456789abcdef",
            "fence":7_i64,"state":"pending",
        }],
    );
    let completed = batch(
        namespace,
        vec![doc! {
            "_id":"manifest:first","schema":1_i64,"kind":"manifest","migration":"first",
            "checksum":"first-digest","completed":true,"completion_attempt":"attempt:finished",
        }],
    );
    let pending = batch(
        namespace,
        vec![doc! {
            "_id":"manifest:first","schema":1_i64,"kind":"manifest","migration":"first",
            "checksum":"first-digest","completed":false,
        }],
    );
    let now = DateTime::from_millis(1000);
    let lock = doc! {"ok":1,"value":{
        "_id":"runner","schema":1_i64,"kind":"lease","fence":8_i64,
        "holder":"attempt:fixture","acquired_at":now,"expires_at":DateTime::from_millis(31_000),
    }};
    let history_filter = unsupported_history_filter::<Step>();
    let barrier_filter = doc! {"_id":"destructive_ddl"};
    let manifest_filter = doc! {"_id":"manifest:first"};
    let claim_filter = doc! {"_id":"runner","schema":1_i64,"kind":"lease",
    "fence":{"$lt":i64::MAX},"$expr":{"$lte":["$expires_at","$$NOW"]}};
    let identity = Identity::new("fixture-source", "fixture-image").unwrap();

    for (reads, filters, refusal) in [
        (
            vec![history],
            vec![&history_filter],
            Some("unknown migration history; older migrator refused"),
        ),
        (
            vec![empty.clone(), barrier],
            vec![&history_filter, &barrier_filter],
            Some("destructive index operation is unsettled; stop its client and reconcile server effects before reviewed forward recovery"),
        ),
        (
            vec![empty.clone(), empty.clone(), completed],
            vec![&history_filter, &barrier_filter, &manifest_filter],
            Some("migration completed concurrently; verify status"),
        ),
        (
            vec![empty.clone(), empty, pending, lock, doc! {"ok":1,"n":1}],
            vec![&history_filter, &barrier_filter, &manifest_filter],
            None,
        ),
    ] {
        let (address, mut commands, peer) =
            start_peer_with_hello(reads.into_iter().chain([doc! {"ok":1}]),
                doc! {"logicalSessionTimeoutMinutes":30}).await;
        let client = client(address).await;
        let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
        let result = ledger.claim(&identity).await;
        for (index, filter) in filters.into_iter().enumerate() {
            let find = commands.try_recv().unwrap();
            assert_eq!(find.keys().next().unwrap(), "find");
            assert_eq!(find.get_document("filter").unwrap(), filter);
            assert_eq!(find.get_bool("startTransaction").ok(), (index == 0).then_some(true));
            assert!(!find.get_bool("autocommit").unwrap());
        }
        if let Some(refusal) = refusal {
            assert_eq!(result.err(), Some(refusal));
            let abort = tokio::time::timeout(Duration::from_secs(3), commands.recv())
                .await.unwrap().unwrap();
            assert_eq!(abort.keys().next().unwrap(), "abortTransaction");
        } else {
            let lease = result.unwrap();
            let claim = commands.try_recv().unwrap();
            assert_eq!(claim.keys().next().unwrap(), "findAndModify");
            assert_eq!(claim.get_document("query").unwrap(), &claim_filter);
            assert_eq!(claim.get_array("update").unwrap(), &vec![doc! {
                "$set":{"holder":&lease.attempt,"acquired_at":"$$NOW",
                "expires_at":{"$add":["$$NOW",30_000_i64]},"fence":{"$add":["$fence",1_i64]}}
            }.into()]);
            let insert = commands.try_recv().unwrap();
            assert_eq!(insert.keys().next().unwrap(), "insert");
            let mut attempt = insert.get_array("documents").unwrap()[0].as_document().unwrap().clone();
            assert_eq!(attempt.remove("_id").unwrap().as_str(), Some(lease.attempt.as_str()));
            assert_eq!(attempt, doc! {"schema":1_i64,"kind":"attempt","migration":"first",
                "checksum":"first-digest","source":"fixture-source","image":"fixture-image",
                "fence":8_i64,"started_at":now,"outcome":"running"});
            assert_eq!(lease.fence, 8);
            assert_eq!(commands.try_recv().unwrap().keys().next().unwrap(), "commitTransaction");
        }
        assert!(commands.try_recv().is_err());
        peer.abort();
    }
}

#[tokio::test]
async fn abort_claim_registers_only_the_exact_successor_in_its_transaction() {
    let ns = "fixture.fixture_migrations";
    let none = batch(ns, vec![]);
    let manifest = batch(
        ns,
        vec![doc! {"_id":"manifest:first","schema":1_i64,
        "kind":"manifest","migration":"first","checksum":"first-digest","completed":false}],
    );
    let now = DateTime::from_millis(1000);
    let claimed = doc! {"ok":1,"value":{"_id":"runner","schema":1_i64,"kind":"lease","fence":8_i64,
    "holder":"fixture-holder","acquired_at":now,"expires_at":now}};
    let acknowledged = doc! {"ok":1,"n":1,"nModified":1};
    let identity = Identity::new("fixture-source", "fixture-image").unwrap();

    for (barrier_state, previous, expected) in [
        (Some("pending"), 7, Err("destructive index operation is unsettled; stop its client and reconcile server effects before reviewed forward recovery")),
        (None, 6, Err("abort predecessor changed; reconcile before retry")),
        (Some("settled"), 7, Ok(())),
    ] {
        let existing_barrier = barrier_state.map(|state| doc! {"_id":"destructive_ddl",
            "schema":1_i64,"kind":"index_abort","migration":"first","checksum":"first-digest",
            "attempt":"attempt:0123456789abcdef0123456789abcdef","fence":7_i64,"state":state});
        let mut replies = vec![none.clone(), batch(ns, existing_barrier.into_iter().collect())];
        if barrier_state != Some("pending") {
            replies.extend([manifest.clone(), claimed.clone(), acknowledged.clone()]);
        }
        if expected.is_ok() {
            replies.push(acknowledged.clone());
        }
        replies.push(doc! {"ok":1});
        let (address, mut commands, peer) =
            start_peer_with_hello(replies, doc! {"logicalSessionTimeoutMinutes":30}).await;
        let client = client(address).await;
        let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
        let result = ledger.claim_abort(&identity, previous).await;
        assert_eq!(result.as_ref().map(|_| ()).map_err(|error| *error), expected);

        let history = commands.try_recv().unwrap();
        assert_eq!(history.get_document("filter").unwrap(), &unsupported_history_filter::<Step>());
        assert!(history.get_bool("startTransaction").unwrap());
        let same_transaction = |command: &Document| {
            assert_eq!(command.get("lsid"), history.get("lsid"));
            assert_eq!(command.get("txnNumber"), history.get("txnNumber"));
        };
        let barrier = commands.try_recv().unwrap();
        same_transaction(&barrier);
        assert_eq!(barrier.get_document("filter").unwrap(), &doc! {"_id":"destructive_ddl"});
        if barrier_state != Some("pending") {
            let manifest = commands.try_recv().unwrap();
            same_transaction(&manifest);
            assert_eq!(manifest.get_document("filter").unwrap(), &doc! {"_id":"manifest:first"});
            let runner = commands.try_recv().unwrap();
            same_transaction(&runner);
            assert_eq!(
                runner.get_document("query").unwrap(),
                &doc! {"_id":"runner","schema":1_i64,"kind":"lease","fence":{"$lt":i64::MAX},
                    "$expr":{"$lte":["$expires_at","$$NOW"]}},
            );
            let attempt = commands.try_recv().unwrap();
            same_transaction(&attempt);
            let row = attempt.get_array("documents").unwrap()[0].as_document().unwrap();
            assert_eq!(row.get_i64("fence").unwrap(), 8);
            assert_eq!(row.get_str("outcome").unwrap(), "running");
            if let Ok(lease) = result {
                assert_eq!(row.get_str("_id").unwrap(), lease.attempt.as_str());
                let barrier_write = commands.try_recv().unwrap();
                same_transaction(&barrier_write);
                let write = barrier_write.get_array("updates").unwrap()[0].as_document().unwrap();
                assert_eq!(write.get_document("q").unwrap(), &doc! {"_id":"destructive_ddl"});
                assert!(write.get_bool("upsert").unwrap());
                assert_eq!(
                    write.get_document("u").unwrap(),
                    &doc! {"_id":"destructive_ddl","schema":1_i64,"kind":"index_abort",
                        "migration":"first","checksum":"first-digest","attempt":lease.attempt,
                        "fence":8_i64,"state":"pending"},
                );
            }
        }
        let terminal = tokio::time::timeout(Duration::from_secs(3), commands.recv())
            .await.unwrap().unwrap();
        same_transaction(&terminal);
        assert_eq!(
            terminal.keys().next().unwrap(),
            if expected.is_ok() { "commitTransaction" } else { "abortTransaction" }
        );
        assert!(commands.try_recv().is_err());
        peer.abort();
    }
}

#[tokio::test]
async fn completion_checks_lease_and_receipt_before_publishing_manifest() {
    let empty = batch("fixture.fixture_migrations", vec![]);
    let matched = doc! {"ok":1,"n":1,"nModified":1};
    let lost = doc! {"ok":1,"n":0,"nModified":0};
    let lease = Lease {
        attempt: "attempt:owned".into(),
        fence: 8,
    };
    let expected_filter = [
        doc! {"_id":"runner","schema":1_i64,"kind":"lease","holder":"attempt:owned",
        "fence":8_i64,"$expr":{"$gt":["$expires_at","$$NOW"]}},
        doc! {"_id":"attempt:owned","schema":1_i64,"kind":"attempt","fence":8_i64,
        "outcome":"running","migration":"first","checksum":"first-digest"},
        doc! {"_id":"manifest:first","schema":1_i64,"checksum":"first-digest","completed":false},
    ];

    for (updates, expected) in [
        (
            vec![lost.clone()],
            Err("migration lease lost before completion"),
        ),
        (vec![matched.clone(), lost], Err("migration attempt drift")),
        (vec![matched.clone(), matched.clone(), matched], Ok(())),
    ] {
        let count = updates.len();
        let replies = [empty.clone()]
            .into_iter()
            .chain(updates)
            .chain([doc! {"ok":1}]);
        let (address, mut commands, peer) =
            start_peer_with_hello(replies, doc! {"logicalSessionTimeoutMinutes":30}).await;
        let client = client(address).await;
        let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
        assert_eq!(ledger.finish(&lease, Ok(2)).await, expected);
        let barrier = commands.try_recv().unwrap();
        assert_eq!(barrier.keys().next().unwrap(), "find");
        assert_eq!(
            barrier.get_document("filter").unwrap(),
            &doc! {"_id":"destructive_ddl"}
        );
        assert!(barrier.get_bool("startTransaction").unwrap());
        for filter in &expected_filter[..count] {
            let update = commands.try_recv().unwrap();
            assert_eq!(update.keys().next().unwrap(), "update");
            assert_eq!(
                update.get_document("lsid").unwrap(),
                barrier.get_document("lsid").unwrap()
            );
            assert_eq!(
                update.get_i64("txnNumber").unwrap(),
                barrier.get_i64("txnNumber").unwrap()
            );
            let write = update.get_array("updates").unwrap()[0]
                .as_document()
                .unwrap();
            assert_eq!(write.get_document("q").unwrap(), filter);
            if filter.get_str("_id").unwrap() == "attempt:owned" {
                assert_eq!(
                    write.get_document("u").unwrap(),
                    &doc! {"$set":{"outcome":"completed","changed":2_i64,"reason":null},
                    "$currentDate":{"finished_at":true}}
                );
            }
            if filter.get_str("_id").unwrap() == "manifest:first" {
                assert_eq!(
                    write.get_document("u").unwrap(),
                    &doc! {
                        "$set":{"completed":true,"completion_attempt":"attempt:owned"}
                    }
                );
            }
        }
        let terminal = tokio::time::timeout(Duration::from_secs(3), commands.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            terminal.keys().next().unwrap(),
            if expected.is_ok() {
                "commitTransaction"
            } else {
                "abortTransaction"
            }
        );
        assert!(commands.try_recv().is_err());
        peer.abort();
    }
}

#[tokio::test]
async fn settlement_checks_dispatch_and_preserves_the_failed_receipt() {
    let attempt = "attempt:0123456789abcdef0123456789abcdef";
    let lease = Lease {
        attempt: attempt.into(),
        fence: 8,
    };
    let runner = doc! {"_id":"runner","schema":1_i64,"kind":"lease","holder":attempt,
    "fence":8_i64,"$expr":{"$gt":["$expires_at","$$NOW"]}};
    let receipt = doc! {"_id":attempt,"schema":1_i64,"kind":"attempt","fence":8_i64,
    "outcome":"running","migration":"first","checksum":"first-digest"};
    let changes = doc! {"$set":{"outcome":"failed","changed":null,"reason":"fixture refusal"},
    "$currentDate":{"finished_at":true}};
    let matched = doc! {"ok":1,"n":1,"nModified":1};
    let lost = doc! {"ok":1,"n":0,"nModified":0};

    for (observed, dispatch, phase_filter, settlement_matched, expected) in [
        (
            "pending", None, None, false,
            Err("destructive index operation is unsettled; stop its client and reconcile server effects before reviewed forward recovery"),
        ),
        ("settled", None, None, false, Ok(())),
        ("pending", Some(false), Some("pending"), true, Ok(())),
        ("draining", Some(true), Some("draining"), true, Ok(())),
        (
            "pending", Some(true), Some("draining"), false,
            Err("destructive operation settlement lost"),
        ),
    ] {
        let barrier = doc! {"_id":"destructive_ddl","schema":1_i64,"kind":"index_abort",
            "migration":"first","checksum":"first-digest","attempt":attempt,"fence":8_i64,
            "state":observed};
        let mut replies = vec![batch("fixture.fixture_migrations", vec![barrier.clone()])];
        if phase_filter.is_some() {
            replies.push(if settlement_matched { matched.clone() } else { lost.clone() });
        }
        if expected.is_ok() {
            replies.extend([matched.clone(), matched.clone()]);
        }
        replies.push(doc! {"ok":1});
        let (address, mut commands, peer) =
            start_peer_with_hello(replies, doc! {"logicalSessionTimeoutMinutes":30}).await;
        let client = client(address).await;
        let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
        let result = match dispatch {
            Some(dispatched) => ledger.settle_abort(&lease, dispatched, "fixture refusal").await,
            None => ledger.finish(&lease, Err("fixture refusal")).await,
        };
        assert_eq!(result, expected);
        let find = commands.try_recv().unwrap();
        assert_eq!(find.get_document("filter").unwrap(), &doc! {"_id":"destructive_ddl"});
        assert!(find.get_bool("startTransaction").unwrap());
        let updates = |command: &Document| {
            assert_eq!(command.get_str("update").unwrap(), "fixture_migrations");
            assert_eq!(command.get("lsid"), find.get("lsid"));
            assert_eq!(command.get("txnNumber"), find.get("txnNumber"));
            command.get_array("updates").unwrap()[0].as_document().unwrap().clone()
        };
        if let Some(phase) = phase_filter {
            let mut expected_filter = barrier;
            expected_filter.insert("state", phase);
            let update = updates(&commands.try_recv().unwrap());
            assert_eq!(update.get_document("q").unwrap(), &expected_filter);
            assert_eq!(update.get_document("u").unwrap(), &doc! {"$set":{"state":"settled"}});
        }
        if expected.is_ok() {
            let mut expected_runner = runner.clone();
            if dispatch.is_some() {
                expected_runner.remove("$expr");
            }
            let update = updates(&commands.try_recv().unwrap());
            assert_eq!(update.get_document("q").unwrap(), &expected_runner);
            assert_eq!(
                update.get_array("u").unwrap(),
                &vec![doc! {"$set":{"expires_at":"$$NOW"}}.into()]
            );
            let update = updates(&commands.try_recv().unwrap());
            assert_eq!(update.get_document("q").unwrap(), &receipt);
            assert_eq!(update.get_document("u").unwrap(), &changes);
        }
        let terminal = tokio::time::timeout(Duration::from_secs(3), commands.recv())
            .await.unwrap().unwrap();
        assert_eq!(
            terminal.keys().next().unwrap(),
            if expected.is_ok() { "commitTransaction" } else { "abortTransaction" }
        );
        assert!(commands.try_recv().is_err());
        peer.abort();
    }
}

#[tokio::test]
async fn uncertain_completion_reconciles_only_at_the_recorded_snapshot() {
    let namespace = "fixture.fixture_migrations";
    let time = Timestamp {
        time: 42,
        increment: 7,
    };
    let lease = Lease {
        attempt: "attempt:owned".into(),
        fence: 8,
    };
    let matched = doc! {"ok":1,"n":1,"nModified":1};
    let unknown_commit = doc! {
        "ok":0,"code":2,"errmsg":"fixture cannot determine the commit outcome",
        "errorLabels":["UnknownTransactionCommitResult"]
    };

    for (outcome, snapshot, observed, expected, receipt_fields) in [
        (
            Ok(2),
            None,
            false,
            Err("migration commit has no reconciliation time"),
            doc! {"outcome":"completed","changed":2_i64,"reason":null},
        ),
        (
            Ok(2),
            Some(time),
            false,
            Err("migration completion commit unknown; inspect status"),
            doc! {"outcome":"completed","changed":2_i64,"reason":null},
        ),
        (
            Ok(2),
            Some(time),
            true,
            Ok(()),
            doc! {"outcome":"completed","changed":2_i64,"reason":null},
        ),
        (
            Err("fixture refusal"),
            Some(time),
            true,
            Ok(()),
            doc! {"outcome":"failed","changed":null,"reason":"fixture refusal"},
        ),
    ] {
        let mut replies = vec![batch(namespace, vec![]), matched.clone(), matched.clone()];
        if outcome.is_ok() {
            replies.push(matched.clone());
        }
        if let Some(snapshot) = snapshot {
            replies
                .last_mut()
                .unwrap()
                .insert("operationTime", snapshot);
        }
        replies.push(unknown_commit.clone());
        if snapshot.is_some() {
            let evidence = observed.then(|| doc! {"_id":&lease.attempt});
            replies.push(batch(namespace, evidence.into_iter().collect()));
        }
        let (address, mut commands, peer) =
            start_peer_with_hello(replies, doc! {"logicalSessionTimeoutMinutes":30}).await;
        let client = client(address).await;
        let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
        assert_eq!(ledger.finish(&lease, outcome).await, expected);

        let barrier = commands.try_recv().unwrap();
        assert_eq!(
            barrier.get_document("filter").unwrap(),
            &doc! {"_id":"destructive_ddl"}
        );
        for _ in 0..(2 + usize::from(outcome.is_ok())) {
            let update = commands.try_recv().unwrap();
            assert_eq!(update.get_str("update").unwrap(), "fixture_migrations");
            assert_eq!(update.get("lsid"), barrier.get("lsid"));
            assert_eq!(update.get("txnNumber"), barrier.get("txnNumber"));
        }
        let commit = commands.try_recv().unwrap();
        assert_eq!(commit.keys().next().unwrap(), "commitTransaction");
        assert_eq!(commit.get("lsid"), barrier.get("lsid"));
        assert_eq!(commit.get("txnNumber"), barrier.get("txnNumber"));
        if let Some(snapshot) = snapshot {
            let readback = commands.try_recv().unwrap();
            assert_eq!(readback.get_str("find").unwrap(), "fixture_migrations");
            assert_ne!(readback.get("lsid"), barrier.get("lsid"));
            assert!(!readback.contains_key("txnNumber"));
            assert_eq!(
                readback.get_document("readConcern").unwrap(),
                &doc! {"level":"snapshot","atClusterTime":snapshot},
            );
            let mut filter = doc! {"_id":&lease.attempt,"schema":1_i64,"kind":"attempt",
            "migration":"first","checksum":"first-digest","fence":8_i64};
            filter.extend(receipt_fields);
            assert_eq!(readback.get_document("filter").unwrap(), &filter);
        }
        assert!(commands.try_recv().is_err());
        peer.abort();
    }
}

#[tokio::test]
async fn begin_abort_requires_exact_pending_barrier_and_one_match() {
    let (address, mut commands, peer) = start_peer([
        doc! {"ok":1, "n":0, "nModified":0},
        doc! {"ok":1, "n":1, "nModified":0},
        doc! {"ok":1, "n":2, "nModified":2},
        doc! {"ok":0, "code":2, "errmsg":"fixture refusal"},
    ])
    .await;
    let client = client(address).await;
    let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
    let lease = Lease {
        attempt: "attempt:owned".into(),
        fence: 8,
    };
    let update = doc! {
        "q":{"_id":"destructive_ddl","schema":1_i64,"kind":"index_abort",
             "migration":"first","checksum":"first-digest","attempt":"attempt:owned",
             "fence":8_i64,"state":"pending"},
        "u":{"$set":{"state":"draining"}},
    };
    for expected in [
        Err("destructive operation barrier lost before dispatch"),
        Ok(()),
        Err("destructive operation barrier lost before dispatch"),
        Err("destructive index operation is unsettled; stop its client and reconcile server effects before reviewed forward recovery"),
    ] {
        assert_eq!(ledger.begin_abort(&lease).await, expected);
        let command = commands.try_recv().unwrap();
        assert_eq!(command.get_str("update").unwrap(), "fixture_migrations");
        assert_eq!(command.get_array("updates").unwrap(), &vec![update.clone().into()]);
        assert!(commands.try_recv().is_err());
    }
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn renewal_requires_one_owned_row_with_an_unexpired_lease() {
    let (address, mut commands, peer) =
        start_peer([0, 1, 2].map(|n| doc! {"ok":1, "n":n, "nModified":n})).await;
    let client = client(address).await;
    let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
    let lease = Lease {
        attempt: "attempt:owned".into(),
        fence: 8,
    };
    for expected in [
        Err("migration lease lost"),
        Ok(()),
        Err("migration lease lost"),
    ] {
        assert_eq!(ledger.renew(&lease).await, expected);
        let command = commands.try_recv().unwrap();
        assert_eq!(command.get_str("update").unwrap(), "fixture_migrations");
        assert_eq!(command.get_array("updates").unwrap(), &vec![doc! {
            "q":{"_id":"runner","schema":1_i64,"kind":"lease","holder":"attempt:owned","fence":8_i64,
                 "$expr":{"$gt":["$expires_at","$$NOW"]}},
            "u":[{"$set":{"expires_at":{"$add":["$$NOW",30_000_i64]}}}],
        }.into()]);
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[tokio::test]
async fn bootstrap_accepts_only_the_namespace_exists_command_error() {
    let namespace = "fixture.fixture_migrations";
    let reads = |_| batch(namespace, vec![]);
    let exists = doc! {"ok":0,"code":48,"errmsg":"collection exists"};
    let refusal = doc! {"ok":0,"code":49,"errmsg":"different error"};
    let replies = (0..6)
        .map(reads)
        .chain([exists, doc! {"ok":1,"n":1}, doc! {"ok":1,"n":1}])
        .chain((0..6).map(reads))
        .chain([refusal]);
    let (address, mut commands, peer) = start_peer(replies).await;
    let client = client(address).await;
    let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
    assert_eq!(ledger.initialize().await, Ok(()));
    assert_eq!(
        ledger.initialize().await,
        Err("migration ledger bootstrap unavailable")
    );
    let names: Vec<_> = (0..16)
        .map(|_| commands.try_recv().unwrap().keys().next().unwrap().clone())
        .collect();
    assert_eq!(
        names,
        [
            "find", "find", "find", "find", "find", "find", "create", "insert", "insert", "find",
            "find", "find", "find", "find", "find", "create"
        ]
    );
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[tokio::test]
async fn completed_reads_only_the_exact_durable_receipt() {
    let ns = "fixture.fixture_migrations";
    let pending = doc! {
        "_id":"manifest:first","schema":1_i64,"kind":"manifest",
        "migration":"first","checksum":"first-digest","completed":false,
    };
    let mut complete = pending.clone();
    complete.insert("completed", true);
    complete.insert("completion_attempt", "attempt:recorded");
    let mut malformed = complete.clone();
    malformed.insert("completion_attempt", false);
    let receipt_filter = doc! {
        "_id":"attempt:recorded","schema":1_i64,"kind":"attempt",
        "migration":"first","checksum":"first-digest","outcome":"completed",
    };
    let read_error = doc! {"ok":0,"code":2,"errmsg":"fixture refusal"};

    for (manifest_reply, receipt_reply, expected) in [
        (batch(ns, vec![]), None, Ok(false)),
        (batch(ns, vec![pending]), None, Ok(false)),
        (
            batch(ns, vec![malformed]),
            None,
            Err("migration completion receipt missing or premature"),
        ),
        (
            read_error.clone(),
            None,
            Err("migration completion unavailable"),
        ),
        (
            batch(ns, vec![complete.clone()]),
            Some(batch(ns, vec![])),
            Err("completion receipt missing"),
        ),
        (
            batch(ns, vec![complete.clone()]),
            Some(read_error),
            Err("completion receipt unavailable"),
        ),
        (
            batch(ns, vec![complete]),
            Some(batch(ns, vec![receipt_filter.clone()])),
            Ok(true),
        ),
    ] {
        let reads_receipt = receipt_reply.is_some();
        let replies = std::iter::once(manifest_reply).chain(receipt_reply);
        let (address, mut commands, peer) = start_peer(replies).await;
        let client = client(address).await;
        let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
        assert_eq!(ledger.completed().await, expected);

        let manifest = commands.try_recv().unwrap();
        assert_eq!(manifest.get_str("find").unwrap(), "fixture_migrations");
        assert_eq!(
            manifest.get_document("filter").unwrap(),
            &doc! {"_id":"manifest:first"},
        );
        if reads_receipt {
            let receipt = commands.try_recv().unwrap();
            assert_eq!(receipt.get_str("find").unwrap(), "fixture_migrations");
            assert_eq!(receipt.get_document("filter").unwrap(), &receipt_filter);
        }
        assert!(commands.try_recv().is_err());
        peer.abort();
        assert!(peer.await.unwrap_err().is_cancelled());
    }
}

#[tokio::test]
async fn status_refuses_invalid_completion_counts() {
    let ns = "fixture.fixture_migrations";
    let row =
        |changed| doc! {"outcome":"completed","source":"first","image":"second","changed":changed};
    let (address, mut commands, peer) = start_peer([
        batch(ns, vec![row(mongodb::bson::Bson::Null)]),
        batch(ns, vec![row(4_i64.into())]),
    ])
    .await;
    let client = client(address).await;
    let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
    for _ in 0..2 {
        assert_eq!(
            ledger.status().await,
            Err("migration effect count malformed")
        );
        let command = commands.try_recv().unwrap();
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {"kind":"attempt","migration":"first"}
        );
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[tokio::test]
async fn status_classifies_attempt_outcomes_before_followup_reads() {
    let ns = "fixture.fixture_migrations";
    let attempt = |outcome: &str, fence: i64, changed: mongodb::bson::Bson| {
        doc! {"outcome":outcome,"source":"fixture-source","image":"fixture-image",
        "fence":fence,"changed":changed,"started_at":DateTime::from_millis(123)}
    };
    let (address, mut commands, peer) = start_peer([
        batch(ns, vec![doc! {"outcome":"Completed"}]),
        batch(ns, vec![doc! {"outcome":1_i64}]),
        batch(
            ns,
            vec![
                attempt("running", 3, mongodb::bson::Bson::Null),
                attempt("completed", 2, 3_i64.into()),
                attempt("failed", 1, mongodb::bson::Bson::Null),
            ],
        ),
        batch(ns, vec![]),
        batch(ns, vec![]),
    ])
    .await;
    let client = client(address).await;
    let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
    let attempts = doc! {"kind":"attempt","migration":"first"};
    for refusal in ["migration outcome unknown", "migration outcome malformed"] {
        assert_eq!(ledger.status().await, Err(refusal));
        let read = commands.try_recv().unwrap();
        assert_eq!(read.get_document("filter").unwrap(), &attempts);
        assert!(commands.try_recv().is_err());
    }

    let status = ledger.status().await.unwrap();
    assert_eq!(status["completed"], false);
    assert_eq!(
        status["recent_attempts"],
        serde_json::json!([
            {"outcome":"running","source":"fixture-source","image":"fixture-image",
            "fence":3,"created":null,"started_at":123,"finished_at":null},
            {"outcome":"completed","source":"fixture-source","image":"fixture-image",
            "fence":2,"created":3,"started_at":123,"finished_at":null},
            {"outcome":"failed","source":"fixture-source","image":"fixture-image",
            "fence":1,"created":null,"started_at":123,"finished_at":null},
        ])
    );
    for expected in [
        attempts,
        doc! {"_id":"manifest:first"},
        doc! {"_id":"destructive_ddl"},
    ] {
        let read = commands.try_recv().unwrap();
        assert_eq!(read.get_document("filter").unwrap(), &expected);
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[tokio::test]
async fn isolation_refuses_foreign_or_malformed_resources() {
    let grant = |resource| {
        doc! {"ok":1,"authInfo":{"authenticatedUsers":[{"user":"fixture"}],
        "authenticatedUserPrivileges":[{"resource":resource,"actions":["find"]}]}}
    };
    let (address, mut commands, peer) = start_peer([
        grant(doc! {"db":"fixture","collection":"rows"}),
        grant(doc! {"db":"foreign","collection":"rows"}),
        grant(doc! {"db":"fixture","collection":"rows","cluster":true}),
    ])
    .await;
    let database = client(address).await.database("fixture");
    for expected in [Some("find"), None, None] {
        let authority = read_connection_authority(&database).await.unwrap();
        let actual = isolated_grants(
            &authority,
            "fixture",
            |_| false,
            |c| c == "rows",
            |_, a| a == "find",
        );
        assert_eq!(
            actual
                .as_ref()
                .and_then(|grants| grants.get("rows"))
                .and_then(|actions| actions.first())
                .map(String::as_str),
            expected
        );
        assert_eq!(actual.is_some(), expected.is_some());
        let command = commands.try_recv().unwrap();
        assert_eq!(command.get_i32("connectionStatus").unwrap(), 1);
        assert!(command.get_bool("showPrivileges").unwrap());
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[test]
fn driver_pool_preserves_explicit_sizes() {
    for (max, min, expected) in [
        (None, None, (64, 24)),
        (Some(12), None, (12, 12)),
        (None, Some(40), (64, 40)),
        (Some(4), Some(9), (4, 9)),
    ] {
        let mut options = ClientOptions::default();
        options.max_pool_size = max;
        options.min_pool_size = min;
        options.default_database = Some("app".into());
        configure_application_pool(&mut options);
        assert_eq!(
            (options.max_pool_size, options.min_pool_size),
            (Some(expected.0), Some(expected.1))
        );
        assert_eq!(options.default_database.as_deref(), Some("app"));
        let timeout = Duration::from_secs(7);
        options.server_selection_timeout = Some(timeout);
        for database in ["readiness", "another_readiness_database"] {
            configure_readiness_pool(&mut options, database);
            assert_eq!(
                (options.max_pool_size, options.min_pool_size),
                (Some(1), Some(0))
            );
            assert_eq!(options.default_database.as_deref(), Some(database));
            assert_eq!(options.server_selection_timeout, Some(timeout));
        }
    }
}

#[test]
fn diagnostics_preserve_the_inclusive_time_edges() {
    assert!(!follow_window_contains(0, 0));
    assert!(follow_window_contains(25, 25));
    assert!(!follow_window_contains(25, 26));
    let mut summary = Summary::default();
    for nanos in [24_999_999, 25_000_000, 25_000_001, 5_000_000_001] {
        summary.record(
            Group {
                pool: "fixture",
                route: "fixture".into(),
                worker: "fixture",
                phase: "wait",
                command: "find",
                collection: "rows",
                metric: "command",
            },
            true,
            Duration::from_nanos(nanos),
            None,
            false,
        );
    }
    let rows: Vec<_> = summary.drain().into_rows().collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        DURATION_BOUNDS_US,
        [1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 5_000_000]
    );
    assert_eq!(
        rows[0].value.duration_buckets,
        [0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 1]
    );
}

#[tokio::test]
async fn migration_preflight_refuses_invalid_lease_and_barrier_before_bootstrap() {
    let ns = "fixture.fixture_migrations";
    let empty = batch(ns, vec![]);
    let lease = doc! {
        "_id": "runner", "schema": 1_i64, "kind": "lease", "fence": 0_i64,
        "holder": "", "acquired_at": DateTime::from_millis(0), "expires_at": DateTime::from_millis(0),
    };
    let barrier = doc! {
        "_id": "destructive_ddl", "schema": 1_i64, "kind": "index_abort", "migration": "first",
        "checksum": "first-digest", "attempt": "attempt:éééééééééééééééé", "fence": 1_i64, "state": "pending",
    };
    let changed = |original: &Document, name: &str, replacement: mongodb::bson::Bson| {
        let mut row = original.clone();
        row.insert(name, replacement);
        row
    };
    for (lease, barrier, refusal) in [
        (
            changed(&lease, "fence", (-1_i64).into()),
            None,
            Some("migration lease malformed"),
        ),
        (
            changed(&lease, "fence", 0_i32.into()),
            None,
            Some("migration lease malformed"),
        ),
        (
            changed(&lease, "holder", false.into()),
            None,
            Some("migration lease malformed"),
        ),
        (
            changed(&lease, "expires_at", 0_i64.into()),
            None,
            Some("migration lease malformed"),
        ),
        (
            changed(&lease, "extra", true.into()),
            None,
            Some("migration lease malformed"),
        ),
        (
            changed(&lease, "completed", true.into()),
            None,
            Some("migration lease malformed"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "state", "ready".into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "fence", 0_i64.into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "attempt", "attempt:short".into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(
                &barrier,
                "attempt",
                "invalid:0123456789abcdef0123456789abcdef".into(),
            )),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "checksum", "other".into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "unexpected", true.into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "_id", "runner".into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "schema", 1_i32.into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(&barrier, "kind", "lease".into())),
            Some("destructive operation barrier checksum or shape drift"),
        ),
        (
            lease.clone(),
            Some(changed(
                &changed(&barrier, "migration", "unknown".into()),
                "fence",
                0_i64.into(),
            )),
            Some("destructive operation migration unknown"),
        ),
        (lease.clone(), Some(barrier.clone()), None),
        (
            lease.clone(),
            Some(changed(&barrier, "state", "draining".into())),
            None,
        ),
        (
            lease,
            Some(changed(&barrier, "state", "settled".into())),
            None,
        ),
    ] {
        let has_barrier = barrier.is_some();
        let mut replies = vec![empty.clone(); 1 + Step::STEPS.len()];
        replies.push(batch(ns, vec![lease]));
        replies.extend(barrier.map(|row| batch(ns, vec![row])));
        let (address, mut commands, peer) = start_peer(replies).await;
        let client = client(address).await;
        let ledger = Ledger::for_step(client.clone(), client.database("fixture"), Step::First);
        let result = match refusal {
            Some(_) => ledger.initialize().await,
            None => ledger.preflight().await,
        };
        assert_eq!(result, refusal.map_or(Ok(()), Err));
        let command = commands.try_recv().unwrap();
        assert_eq!(
            command.get_document("filter").unwrap(),
            &unsupported_history_filter::<Step>()
        );
        for step in Step::STEPS {
            let command = commands.try_recv().unwrap();
            assert_eq!(
                command.get_document("filter").unwrap(),
                &doc! {"_id": format!("manifest:{}", step.id())}
            );
        }
        let command = commands.try_recv().unwrap();
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {"_id": "runner"}
        );
        if has_barrier {
            let command = commands.try_recv().unwrap();
            assert_eq!(
                command.get_document("filter").unwrap(),
                &doc! {"_id": "destructive_ddl"}
            );
        }
        assert!(commands.try_recv().is_err());
        peer.abort();
        assert!(peer.await.unwrap_err().is_cancelled());
    }
}

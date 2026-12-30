use cma_kit_mongo::{
    client_options::{configure_application_pool, configure_readiness_pool},
    diagnostics::{follow_window_contains, Group, Summary, DURATION_BOUNDS_US},
    isolation::{isolated_grants, read_connection_authority},
    migrations::{
        checksum_matches, find_step, manifest_completed, next_fence_matches,
        unsupported_history_filter, Lease, Ledger, MigrationStep,
    },
    transactions::CommitResolution,
};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client, ClientSession,
};
use std::time::Duration;

use super::topology_query::start_peer;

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

    async fn start_transaction(_: &mut ClientSession) -> mongodb::error::Result<()> {
        panic!("the fixture covers operations outside a transaction")
    }

    async fn commit_transaction(_: &mut ClientSession) -> CommitResolution<mongodb::error::Error> {
        panic!("the fixture covers operations outside a transaction")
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
        configure_readiness_pool(&mut options, "readiness");
        assert_eq!(
            (options.max_pool_size, options.min_pool_size),
            (Some(1), Some(0))
        );
        assert_eq!(options.default_database.as_deref(), Some("readiness"));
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

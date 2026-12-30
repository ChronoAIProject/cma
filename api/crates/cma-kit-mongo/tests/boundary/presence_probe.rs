use super::topology_query::start_peer;
use cma_kit_mongo::presence_probe::{
    catalog_matches, database_matches, presence_slot, probe, PresenceQuery,
};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client,
};
use std::{net::SocketAddr, time::Duration};

const DEADLINE: Duration = Duration::from_millis(25);

async fn client(address: SocketAddr) -> Client {
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    Client::with_options(options).unwrap()
}

fn cursor(namespace: &str, rows: Vec<Document>) -> Document {
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": namespace, "firstBatch": rows}}
}

fn catalog(rows: &[&str]) -> Document {
    cursor(
        "presence_fixture.$cmd.listCollections",
        rows.iter().map(|name| doc! {"name": *name}).collect(),
    )
}

fn without_driver_metadata(mut command: Document) -> Document {
    for key in ["$readPreference", "lsid"] {
        command.remove(key);
    }
    command
}

#[tokio::test]
async fn snapshot_presence_probe_preserves_commands_and_order() {
    let (address, mut commands, peer) = start_peer([
        catalog(&["zones", "alerts"]),
        cursor("presence_fixture.zones", vec![doc! {"probe": 1_i64}]),
        catalog(&["alerts", "zones"]),
        cursor("presence_fixture.zones", vec![]),
    ])
    .await;
    let db = client(address).await.database("presence_fixture");
    let zones = db.collection("zones");
    let alerts = db.collection("alerts");
    let requests = [
        PresenceQuery {
            collection: &zones,
            filter: &doc! {"score": {"$gt": 9}},
        },
        PresenceQuery {
            collection: &alerts,
            filter: &doc! {"pending": true},
        },
        PresenceQuery {
            collection: &zones,
            filter: &doc! {"open": true},
        },
    ];
    for (hint, expected) in [
        (Some("score_lookup"), vec![false, true, false]),
        (None, vec![false, false, false]),
    ] {
        assert_eq!(probe(&requests, hint, DEADLINE).await, Some(expected));
        assert_eq!(
            without_driver_metadata(commands.try_recv().unwrap()),
            doc! {"listCollections": 1, "nameOnly": false,
            "filter": {"name": {"$in": ["alerts", "zones"]}, "type": "collection"},
            "$db": "presence_fixture"}
        );
        let mut expected = doc! {
            "aggregate": "zones",
            "pipeline": [
                {"$match": {"score": {"$gt": 9}}},
                {"$limit": 1_i64},
                {"$project": {"_id": 0, "probe": {"$literal": 0_i64}}},
                {"$unionWith": {"coll": "alerts", "pipeline": [
                    {"$match": {"pending": true}}, {"$limit": 1_i64},
                    {"$project": {"_id": 0, "probe": {"$literal": 1_i64}}},
                ]}},
                {"$unionWith": {"coll": "zones", "pipeline": [
                    {"$match": {"open": true}}, {"$limit": 1_i64},
                    {"$project": {"_id": 0, "probe": {"$literal": 2_i64}}},
                ]}},
            ],
            "readConcern": {"level": "snapshot"},
            "allowDiskUse": false,
            "maxTimeMS": 25_i32,
            "cursor": {},
            "$db": "presence_fixture",
        };
        if let Some(hint) = hint {
            expected.insert("hint", hint);
        }
        assert_eq!(
            without_driver_metadata(commands.try_recv().unwrap()),
            expected
        );
        assert!(commands.try_recv().is_err());
    }
    assert_eq!(probe(&[], None, DEADLINE).await, None);
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn snapshot_presence_probe_refuses_catalog_or_database_mismatch() {
    assert!(catalog_matches(&["alerts", "zones"], &["zones", "alerts"]));
    assert!(!catalog_matches(&["alerts", "zones"], &["alerts"]));
    assert!(catalog_matches(&["alerts", "zones"], &["alerts", "alerts"]));
    assert!(!catalog_matches(
        &["alerts", "zones"],
        &["alerts", "foreign"]
    ));
    assert!(database_matches("scope", "scope"));
    assert!(!database_matches("scope", "Scope"));
    let (address, mut commands, peer) = start_peer([
        catalog(&["alerts"]),
        catalog(&["alerts", "foreign"]),
        catalog(&["alerts", "zones"]),
    ])
    .await;
    let client = client(address).await;
    let db = client.database("presence_fixture");
    let alerts = db.collection("alerts");
    let zones = db.collection("zones");
    let foreign_zones = client.database("foreign_fixture").collection("zones");
    for tail in [&zones, &zones, &foreign_zones] {
        let requests = [
            PresenceQuery {
                collection: &alerts,
                filter: &doc! {},
            },
            PresenceQuery {
                collection: tail,
                filter: &doc! {},
            },
        ];
        assert_eq!(probe(&requests, None, DEADLINE).await, None);
        let command = commands.try_recv().unwrap();
        assert_eq!(
            command.keys().next().map(String::as_str),
            Some("listCollections")
        );
        assert_eq!(command.get_str("$db").unwrap(), "presence_fixture");
        assert!(commands.try_recv().is_err());
    }
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn snapshot_presence_probe_refuses_invalid_result_rows() {
    assert_eq!(presence_slot(Some(1), 1, &[true, false]), Some(1));
    assert_eq!(presence_slot(Some(0), 1, &[true, false]), None);
    assert_eq!(presence_slot(Some(-1), 1, &[false]), None);
    assert_eq!(presence_slot(None, 1, &[false]), None);
    let malformed = [
        doc! {"probe": 0_i64},
        doc! {"probe": 2_i64},
        doc! {"probe": -1_i64},
        doc! {"probe": 1_i32},
        doc! {"probe": 1_i64, "extra": true},
        doc! {},
    ];
    let count = malformed.len();
    let replies = malformed.into_iter().flat_map(|invalid| {
        [
            catalog(&["zones", "alerts"]),
            cursor(
                "presence_fixture.zones",
                vec![doc! {"probe": 0_i64}, invalid],
            ),
        ]
    });
    let (address, mut commands, peer) = start_peer(replies).await;
    let db = client(address).await.database("presence_fixture");
    let zones = db.collection("zones");
    let alerts = db.collection("alerts");
    let requests = [
        PresenceQuery {
            collection: &zones,
            filter: &doc! {},
        },
        PresenceQuery {
            collection: &alerts,
            filter: &doc! {},
        },
    ];
    for _ in 0..count {
        assert_eq!(probe(&requests, None, DEADLINE).await, None);
        for expected in ["listCollections", "aggregate"] {
            let command = commands.try_recv().unwrap();
            assert_eq!(command.keys().next().map(String::as_str), Some(expected));
        }
        assert!(commands.try_recv().is_err());
    }
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn snapshot_presence_probe_refuses_driver_errors_and_partial_cursor_results() {
    let refusal = doc! {
        "ok": 0, "code": 2, "codeName": "BadValue", "errmsg": "fixture refusal",
    };
    let (address, mut commands, peer) = start_peer([
        refusal.clone(),
        catalog(&["alerts", "zones"]),
        refusal.clone(),
        catalog(&["alerts", "zones"]),
        doc! {
            "ok": 1,
            "cursor": {
                "id": 91_i64, "ns": "presence_fixture.zones",
                "firstBatch": [{"probe": 0_i64}],
            },
        },
        refusal,
        doc! {
            "ok": 1,
            "cursorsKilled": [91_i64], "cursorsNotFound": [],
            "cursorsAlive": [], "cursorsUnknown": [],
        },
    ])
    .await;
    let db = client(address).await.database("presence_fixture");
    let zones = db.collection("zones");
    let alerts = db.collection("alerts");
    let requests = [
        PresenceQuery {
            collection: &zones,
            filter: &doc! {},
        },
        PresenceQuery {
            collection: &alerts,
            filter: &doc! {},
        },
    ];
    for expected in [
        &["listCollections"][..],
        &["listCollections", "aggregate"],
        &["listCollections", "aggregate", "getMore"],
    ] {
        assert_eq!(probe(&requests, None, DEADLINE).await, None);
        for name in expected {
            let command = commands.try_recv().unwrap();
            assert_eq!(command.keys().next().map(String::as_str), Some(*name));
        }
    }
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

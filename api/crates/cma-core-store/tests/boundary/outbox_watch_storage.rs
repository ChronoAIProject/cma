//! The commands that read and write a late mint watch, as the server receives them.

use cma_core_store::{outbox_debt_storage::WriterError, outbox_watch_storage::*};
use mongodb::{
    bson::{doc, Bson, Document},
    Client, Collection,
};

use super::scripted_server::{accepted, failure, found, matched, server, Commands};

fn debts(client: &Client) -> Collection<Document> {
    client.database("fixture").collection("outbox_debts")
}

fn taken(commands: &Commands, name: &str) -> Vec<Document> {
    let observed = std::mem::take(&mut *commands.lock().unwrap());
    let named = observed
        .into_iter()
        .filter(|command| command.contains_key(name));
    named.collect()
}

fn only(mut commands: Vec<Document>) -> Document {
    assert_eq!(commands.len(), 1, "{commands:?}");
    commands.remove(0)
}

const CLAIM: WatchClaim<'static> = WatchClaim {
    debt_key: "debt",
    member: "member",
    revision: 5,
    lease_until_ms: 90,
};

fn lives() -> Document {
    doc! {"$gt": ["$late_mint_watch.claim.lease_until_ms", {"$toLong": "$$NOW"}]}
}

fn held(condition: Document) -> Document {
    doc! {
        "_id": "debt", "status": "settled", "late_mint_watch.status": "active",
        "late_mint_watch.claim_revision": 5_i64, "late_mint_watch.claim.member": "member",
        "late_mint_watch.claim.lease_until_ms": 90_i64, "$expr": condition,
    }
}

#[tokio::test]
async fn due_watches_are_read_in_the_order_of_their_patrol() {
    let rows = [doc! {"_id": "b"}, doc! {"_id": "a"}];
    let answer = rows.clone();
    let (client, commands) = server(move |_, _| found(answer.clone())).await;
    let debts = debts(&client);
    let watches = WatchRows { debts: &debts };
    let mut read = Vec::new();
    let due = watches.each_due(&[3, 1023], 50, 7, |row| read.push(row));
    due.await.unwrap();
    assert_eq!(read, rows);

    let find = only(taken(&commands, "find"));
    assert_eq!(find.get_i64("limit").unwrap(), 7);
    assert_eq!(
        find.get_document("sort").unwrap(),
        &doc! {"late_mint_watch.next_patrol_at_ms": 1, "_id": 1}
    );
    let filter = find.get_document("filter").unwrap();
    assert_eq!(filter.get_str("status").unwrap(), "settled");
    assert_eq!(filter.get_str("late_mint_watch.status").unwrap(), "active");
    assert_eq!(
        filter.get_document("shard_id").unwrap(),
        &doc! {"$in": [3_i32, 1023_i32]}
    );
    assert_eq!(
        filter
            .get_document("late_mint_watch.next_patrol_at_ms")
            .unwrap(),
        &doc! {"$lte": 50_i64}
    );
    // A claim is free from the given time on, and its member has a visible name.
    let free = filter.get_document("$expr").unwrap().get_array("$or");
    let free = free.unwrap()[1].as_document().unwrap();
    let free = free.get_array("$and").unwrap();
    let time = "$late_mint_watch.claim.lease_until_ms";
    assert!(free.contains(&Bson::Document(doc! {"$lte": [time, 50_i64]})));
    assert!(free.contains(&Bson::Document(doc! {"$gt": [time, 0_i64]})));
    assert!(free[2].as_document().unwrap().contains_key("$cond"));

    let (client, _) = server(|_, _| failure(13, false)).await;
    let debts = self::debts(&client);
    let watches = WatchRows { debts: &debts };
    let refused = watches.each_due(&[3], 50, 7, |_| panic!("no row")).await;
    assert!(matches!(refused, Err(WriterError::Mongo(_))));
}

#[tokio::test]
async fn a_claim_compares_the_whole_stored_watch() {
    let (client, commands) = server(|_, command| {
        let stored = command.get_document("query").unwrap();
        match stored.get_str("_id").unwrap() {
            "debt" => doc! {"ok": 1, "value": {"_id": "debt"}},
            _ => doc! {"ok": 1, "value": null},
        }
    })
    .await;
    let debts = debts(&client);
    let watches = WatchRows { debts: &debts };
    let (stored_claim, stored_revision) = (Bson::from(doc! {"member": "old"}), Bson::Int32(4));
    let read = ReadWatch {
        debt_key: "debt",
        sandbox_id: "sandbox",
        owner_id: "owner",
        shard_id: 9,
        attempts: 2,
        next_patrol_at_ms: 40,
        stored_claim: Some(&stored_claim),
        stored_claim_revision: Some(&stored_revision),
    };
    assert!(watches.claim(read, CLAIM).await.unwrap());
    let command = only(taken(&commands, "findAndModify"));
    assert_eq!(
        command.get_document("update").unwrap(),
        &doc! {"$set": {
            "late_mint_watch.claim_revision": 5_i64,
            "late_mint_watch.claim": {"member": "member", "lease_until_ms": 90_i64},
        }}
    );
    let mut filter = command.get_document("query").unwrap().clone();
    let conditions = filter.remove("$expr").unwrap();
    assert_eq!(
        filter,
        doc! {
            "_id": "debt", "sandbox_id": "sandbox", "owner_id": "owner", "shard_id": 9_i32,
            "status": "settled", "late_mint_watch.status": "active",
            "late_mint_watch.attempts": 2_i64, "late_mint_watch.next_patrol_at_ms": 40_i64,
        }
    );
    let conditions = conditions.as_document().unwrap().get_array("$and").unwrap();
    let now = doc! {"$toLong": "$$NOW"};
    for condition in [
        doc! {"$gt": [90_i64, &now]},
        doc! {"$lte": ["$late_mint_watch.next_patrol_at_ms", &now]},
        // The stored value is compared with its own type and is never read as an expression.
        doc! {"$eq": ["$late_mint_watch.claim", {"$literal": stored_claim.clone()}]},
        doc! {"$eq": ["$late_mint_watch.claim_revision", {"$literal": 4_i32}]},
    ] {
        assert!(conditions.contains(&Bson::Document(condition)));
    }

    // A watch without a claim asks for the absence of both fields. Another row is not taken.
    let unclaimed = ReadWatch {
        debt_key: "other",
        stored_claim: None,
        stored_claim_revision: None,
        ..read
    };
    assert!(!watches.claim(unclaimed, CLAIM).await.unwrap());
    let command = only(taken(&commands, "findAndModify"));
    let filter = command.get_document("query").unwrap();
    let conditions = filter.get_document("$expr").unwrap().get_array("$and");
    for field in ["claim", "claim_revision"] {
        let absent = doc! {"$eq": [{"$type": format!("$late_mint_watch.{field}")}, "missing"]};
        assert!(conditions
            .clone()
            .unwrap()
            .contains(&Bson::Document(absent)));
    }
}

#[tokio::test]
async fn each_end_of_a_patrol_writes_its_own_fields() {
    let (client, commands) = server(|_, _| matched(1)).await;
    let debts = debts(&client);
    let watches = WatchRows { debts: &debts };
    let targets = || Bson::Array(vec![Bson::String("target".into())]);
    let written = || {
        let update = only(taken(&commands, "update"));
        let update = update.get_array("updates").unwrap()[0].as_document();
        let update = update.unwrap();
        let part = |name| update.get_document(name).unwrap().clone();
        (part("q"), part("u"))
    };

    let observed = watches.write_targets(CLAIM, targets()).await;
    assert_eq!(observed.unwrap(), 1);
    assert_eq!(
        written(),
        (
            held(lives()),
            doc! {"$set": {"late_mint_watch.targets": targets()}}
        )
    );

    let ended = doc! {"$and": [
        lives(),
        {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
        {"$lte": ["$late_mint_watch.expires_at_ms", 70_i64]},
    ]};
    let released = || doc! {"late_mint_watch.claim": "", "late_mint_watch.last_error": ""};
    let revoked = |after_horizon| WatchFinish::Revoked {
        targets: targets(),
        revoked_keys: vec!["key".into()],
        after_horizon,
    };
    let revoked_fields = doc! {
        "late_mint_watch.targets": targets(), "late_mint_watch.status": "revoked",
        "late_mint_watch.revoked_at_ms": 70_i64, "late_mint_watch.revoked_keys": ["key"],
    };
    let exhausted = WatchFinish::Exhausted { targets: targets() };
    let exhausted_fields = doc! {
        "late_mint_watch.targets": targets(), "late_mint_watch.status": "exhausted",
        "late_mint_watch.exhausted_at_ms": 70_i64,
    };
    let again = |targets, last_error| WatchFinish::Rescheduled {
        targets,
        next_patrol_at_ms: 99,
        last_error,
    };
    let next = || doc! {"late_mint_watch.next_patrol_at_ms": 99_i64};
    let failed = doc! {
        "late_mint_watch.targets": targets(), "late_mint_watch.next_patrol_at_ms": 99_i64,
        "late_mint_watch.last_error": "unavailable",
    };
    for (finish, condition, set, unset) in [
        (revoked(false), lives(), revoked_fields.clone(), released()),
        (revoked(true), ended.clone(), revoked_fields, released()),
        (exhausted, ended, exhausted_fields, released()),
        (again(None, None), lives(), next(), released()),
        (
            again(Some(targets()), Some("unavailable")),
            lives(),
            failed,
            doc! {"late_mint_watch.claim": ""},
        ),
    ] {
        assert_eq!(watches.finish(CLAIM, finish, 70).await.unwrap(), 1);
        let attempts = doc! {"late_mint_watch.attempts": 1_i64};
        assert_eq!(
            written(),
            (
                held(condition),
                doc! {"$set": set, "$unset": unset, "$inc": attempts}
            )
        );
    }

    let (client, _) = server(|_, _| matched(0)).await;
    let debts = self::debts(&client);
    let watches = WatchRows { debts: &debts };
    let lost = watches.write_targets(CLAIM, targets()).await;
    assert_eq!(lost.unwrap(), 0);
}

#[test]
fn only_a_closed_watch_may_be_deleted() {
    let filter = closed_watch_filter();
    let ways = filter.get_array("$or").unwrap();
    let [none, revoked, exhausted] = ways.as_slice() else {
        panic!("three ways: {ways:?}")
    };
    assert_eq!(
        none.as_document().unwrap(),
        &doc! {"late_mint_watch": {"$exists": false}}
    );
    for (way, status, conditions) in [(revoked, "revoked", 7), (exhausted, "exhausted", 5)] {
        let way = way.as_document().unwrap();
        assert_eq!(way.get_str("late_mint_watch.status").unwrap(), status);
        assert_eq!(
            way.get_document("late_mint_watch.claim").unwrap(),
            &doc! {"$exists": false}
        );
        let evidence = way.get_document("$expr").unwrap().get_array("$and");
        assert_eq!(evidence.unwrap().len(), conditions, "{status}");
    }
}

#[tokio::test]
async fn an_owner_brings_every_linked_row_once() {
    let own = [
        doc! {"_id": "b", "source_guard": "z", "late_mint_watch": 1},
        doc! {"_id": "a", "retirement_successor": {"key": "b"}, "guard_resolution": {"successor_key": "y"}},
        doc! {"_id": "c", "source_guard": "z", "retirement_successor": {"key": "gone"}},
    ];
    let (client, commands) = server(move |name, command| {
        if name != "find" {
            return accepted();
        }
        let filter = command.get_document("filter").unwrap();
        match filter.get_str("_id") {
            Ok("gone") => found([]),
            Ok(key) => found([doc! {"_id": key, "late_mint_watch": 1}]),
            Err(_) => found(own.clone()),
        }
    })
    .await;
    let debts = debts(&client);
    let watches = WatchRows { debts: &debts };
    let mut session = client.start_session().await.unwrap();
    let closed = |row: &Document| !row.contains_key("late_mint_watch");
    let read = watches.of_owner(&mut session, "owner", closed).await;
    let row = |key: &str, closed| WatchedRow {
        debt_key: key.into(),
        closed,
    };
    assert_eq!(
        read.unwrap(),
        OwnerWatches {
            rows: vec![row("b", false), row("a", true), row("c", true)],
            companions: vec![row("y", false), row("z", false)],
        }
    );
    let finds = taken(&commands, "find");
    let asked: Vec<_> = finds
        .iter()
        .map(|find| find.get_document("filter").unwrap().clone())
        .collect();
    assert_eq!(
        asked,
        [
            doc! {"owner_id": "owner"},
            doc! {"_id": "gone"},
            doc! {"_id": "y"},
            doc! {"_id": "z"}
        ]
    );
    let session_of = |find: &Document| find.get_document("lsid").unwrap().clone();
    assert!(finds
        .iter()
        .all(|find| session_of(find) == session_of(&finds[0])));

    // A row without a readable key ends the scan.
    let (client, _) = server(|_, _| found([doc! {"_id": 7_i32}])).await;
    let debts = self::debts(&client);
    let watches = WatchRows { debts: &debts };
    let mut session = client.start_session().await.unwrap();
    let damaged = watches.of_owner(&mut session, "owner", closed).await;
    assert!(matches!(
        damaged,
        Err(WriterError::Invalid("stored string"))
    ));
}

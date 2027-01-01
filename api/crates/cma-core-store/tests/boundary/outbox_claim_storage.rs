//! The commands that read and claim a pending debt, as the server receives them.

use cma_core_store::{outbox_claim_storage::*, outbox_effect_match::exact_field};
use mongodb::bson::{doc, Bson, Document};

use super::scripted_server::{failure, found, matched, server, Commands};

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

/// Run one step against a server that answers in this way.
macro_rules! rows {
    ($rows:ident, $commands:ident, $answer:expr) => {
        let (client, $commands) = server($answer).await;
        let database = client.database("fixture");
        let (debts, members) = (database.collection("debts"), database.collection("members"));
        let ended = doc! {"process": "ended"};
        let $rows = ClaimRows {
            debts: &debts,
            members: &members,
            ended: &ended,
        };
    };
}

fn free(now: impl Into<Bson>) -> Document {
    doc! {"$or": [
        {"$not": [{"$in": [{"$type": "$claim.expires_at_ms"}, ["int", "long"]]}]},
        {"$lte": ["$claim.expires_at_ms", now.into()]},
    ]}
}

fn now() -> Document {
    doc! {"$toLong": "$$NOW"}
}

#[tokio::test]
async fn only_holders_of_due_debts_are_asked_whether_they_ended() {
    rows!(rows, commands, |name, _| match name {
        "distinct" => doc! {"ok": 1, "values": ["a", "", 7, Bson::Null, "b"]},
        _ => found([doc! {"_id": "b"}, doc! {"_id": 7}]),
    });
    assert_eq!(rows.ended_holders(&[3, 1023], 50).await.unwrap(), ["b"]);
    let sent = std::mem::take(&mut *commands.lock().unwrap());
    let [holders, members] = sent.as_slice() else {
        panic!("two reads: {sent:?}")
    };
    assert_eq!(holders.get_str("key").unwrap(), "claim.member");
    assert_eq!(
        holders.get_document("query").unwrap(),
        &doc! {
            "shard_id": {"$in": [3_i32, 1023_i32]}, "status": "pending",
            "next_attempt_at_ms": {"$lte": 50_i64}, "hold": {"$exists": false},
            "claim.expires_at_ms": {"$gt": 50_i64},
        }
    );
    assert_eq!(members.get_str("find").unwrap(), "members");
    assert_eq!(
        members.get_document("filter").unwrap(),
        &doc! {"process": "ended", "_id": {"$in": ["a", "b"]}}
    );
    let concern = members.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");

    assert!(rows.ended_holder("b").await.unwrap());
    let member = only(taken(&commands, "find"));
    assert_eq!(
        member.get_document("filter").unwrap(),
        &doc! {"process": "ended", "_id": "b"}
    );
    let concern = member.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");

    // Without a holder nobody is asked.
    rows!(rows, commands, |_, _| doc! {"ok": 1, "values": [""]});
    assert!(rows.ended_holders(&[3], 50).await.unwrap().is_empty());
    assert_eq!(commands.lock().unwrap().len(), 1);
    rows!(rows, commands, |_, _| found([]));
    assert!(!rows.ended_holder("a").await.unwrap());
    assert_eq!(commands.lock().unwrap().len(), 1);
    rows!(rows, _commands, |_, _| failure(13, false));
    assert!(rows.ended_holders(&[3], 50).await.is_err());
    assert!(rows.ended_holder("a").await.is_err());
}

#[tokio::test]
async fn due_debts_are_free_or_held_by_an_ended_member() {
    rows!(rows, commands, |_, _| found([
        doc! {"_id": "b"},
        doc! {"_id": "a"}
    ]));
    for ended in [vec![], vec!["gone".to_owned()]] {
        let mut due = rows.due(&[3], 50, &ended, 7).await.unwrap();
        let mut keys = Vec::new();
        while due.advance().await.unwrap() {
            let row = due.deserialize_current().unwrap();
            keys.push(row.get_str("_id").unwrap().to_owned());
        }
        assert_eq!(keys, ["b", "a"]);
        let find = only(taken(&commands, "find"));
        assert_eq!(find.get_i64("limit").unwrap(), 7);
        assert_eq!(
            find.get_document("sort").unwrap(),
            &doc! {"next_attempt_at_ms": 1, "_id": 1}
        );
        let claim = if ended.is_empty() {
            free(50_i64)
        } else {
            doc! {"$or": [free(50_i64), {"$in": ["$claim.member", ["gone"]]}]}
        };
        assert_eq!(
            find.get_document("filter").unwrap(),
            &doc! {
                "shard_id": {"$in": [3_i32]}, "status": "pending",
                "next_attempt_at_ms": {"$lte": 50_i64}, "hold": {"$exists": false},
                "$expr": claim,
            }
        );
    }
}

/// The filter of a claim on `debt`, as far as it belongs to the read row.
fn compared(effect: &Document, claim: Document) -> Document {
    let (fence, stored) = (Bson::Int64(6), Bson::from(doc! {"member": "old"}));
    doc! {
        "_id": "debt", "sandbox_id": "sandbox", "owner_id": "owner", "shard_id": 9_i32,
        "status": "pending", "kind": "channel_unbind", "attempts": 2_i64,
        "next_attempt_at_ms": 40_i64, "hold": {"$exists": false},
        "$expr": {"$and": [
            {"$gt": [90_i64, now()]},
            {"$lte": ["$next_attempt_at_ms", now()]},
            claim,
            exact_field("$op_fence", Some(&fence)),
            exact_field("$claim", Some(&stored)),
            exact_field("$claim_revision", None),
            exact_field("$payload", effect.get("payload")),
            exact_field("$prepared", None),
        ]},
    }
}

#[tokio::test]
async fn a_claim_compares_the_whole_read_debt() {
    let effect = doc! {"payload": {"targets": ["$field"]}, "other": 1};
    let (fence, stored) = (Bson::Int64(6), Bson::from(doc! {"member": "old"}));
    let debt = ReadDebt {
        debt_key: "debt",
        sandbox_id: "sandbox",
        owner_id: "owner",
        shard_id: 9,
        kind: "channel_unbind",
        attempts: 2,
        next_attempt_at_ms: 40,
        stored_fence: Some(&fence),
        stored_claim: Some(&stored),
        stored_claim_revision: None,
        stored_effect: &effect,
        effect_fields: &["payload", "prepared"],
    };
    let claim = DebtClaim {
        member: "member",
        revision: 5,
        invalid_metadata: true,
    };
    let time = |ended_holder| ClaimTime {
        expires_at_ms: 90,
        ended_holder,
    };
    rows!(
        rows,
        commands,
        |_, _| doc! {"ok": 1, "value": {"_id": "debt"}}
    );
    let over = doc! {"$or": [free(now()), {"$eq": ["$claim.member", {"$literal": "old"}]}]};
    for (holder, allowed) in [(None, free(now())), (Some("old"), over)] {
        let row = rows.claim(debt, time(holder), claim).await.unwrap();
        assert_eq!(row, Some(doc! {"_id": "debt"}));
        let write = only(taken(&commands, "findAndModify"));
        assert!(write.get_bool("new").unwrap());
        assert_eq!(
            write.get_document("query").unwrap(),
            &compared(&effect, allowed)
        );
        assert_eq!(
            write.get_document("update").unwrap(),
            &doc! {"$set": {
                "claim_revision": 5_i64,
                "claim": {"member": "member", "expires_at_ms": 90_i64, "invalid_metadata": true},
            }}
        );
    }
    rows!(rows, _commands, |_, _| doc! {"ok": 1, "value": Bson::Null});
    let lost = rows.claim(debt, time(None), claim).await.unwrap();
    assert_eq!(lost, None);
}

#[tokio::test]
async fn an_exhausted_debt_is_closed_without_a_claim() {
    let effect = doc! {"payload": {"targets": ["$field"]}, "other": 1};
    let (fence, stored) = (Bson::Int64(6), Bson::from(doc! {"member": "old"}));
    let debt = ReadDebt {
        debt_key: "debt",
        sandbox_id: "sandbox",
        owner_id: "owner",
        shard_id: 9,
        kind: "channel_unbind",
        attempts: 2,
        next_attempt_at_ms: 40,
        stored_fence: Some(&fence),
        stored_claim: Some(&stored),
        stored_claim_revision: None,
        stored_effect: &effect,
        effect_fields: &["payload", "prepared"],
    };
    let time = ClaimTime {
        expires_at_ms: 90,
        ended_holder: None,
    };
    for count in [1, 0] {
        rows!(rows, commands, move |_, _| matched(count));
        let changed = rows.isolate(debt, time, "counter_exhausted").await;
        assert_eq!(changed.unwrap(), count as u64);
        let update = only(taken(&commands, "update"));
        let update = update.get_array("updates").unwrap()[0].as_document();
        let update = update.unwrap();
        assert_eq!(
            update.get_document("q").unwrap(),
            &compared(&effect, free(now()))
        );
        assert_eq!(
            update.get_document("u").unwrap(),
            &doc! {
                "$set": {"status": "dead_letter", "last_error": "counter_exhausted"},
                "$unset": {"claim": ""},
            }
        );
    }
}

#[tokio::test]
async fn an_inventory_counts_by_kind_and_status() {
    let (client, commands) = server(|_, _| found([doc! {"count": 3_i64}])).await;
    let debts = client.database("fixture").collection("debts");
    let mut groups = debt_inventory(&debts, &[3, 4], &["pending", "settled"])
        .await
        .unwrap();
    assert!(groups.advance().await.unwrap());
    let group = groups.deserialize_current().unwrap();
    assert_eq!(group, doc! {"count": 3_i64});
    assert!(!groups.advance().await.unwrap());
    let read = only(taken(&commands, "aggregate"));
    let expected = doc! {"pipeline": [
        {"$match": {
            "shard_id": {"$in": [3_i32, 4_i32]}, "status": {"$in": ["pending", "settled"]},
        }},
        {"$group": {
            "_id": {"kind": "$kind", "status": "$status"},
            "count": {"$sum": 1_i64}, "oldest_created_at_ms": {"$min": "$created_at_ms"},
        }},
    ]};
    assert_eq!(read.get("pipeline"), expected.get("pipeline"));
}

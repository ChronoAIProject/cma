use std::{cell::Cell, net::IpAddr};

use cma_core_store::{outbox_authority_storage::*, outbox_debt_storage::WriterError};
use mongodb::{
    bson::{doc, Bson, Document},
    options::{ClientOptions, ServerAddress},
    Client, Collection, Database,
};

use super::scripted_server::{accepted, found, matched, server};

/// A new database on a disposable replica set of this computer.
pub async fn disposable(prefix: &str) -> (Client, Database) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(matches!(
        options.hosts.as_slice(),
        [ServerAddress::Tcp { host, .. }] if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    ));
    let client = Client::with_options(options).unwrap();
    let database = client.database(&format!("{prefix}_{}", uuid::Uuid::new_v4().simple()));
    (client, database)
}

fn claim(expires_at_ms: i64) -> HeldDebtClaim<'static> {
    HeldDebtClaim {
        debt_key: "debt",
        revision: 3,
        member: "member",
        expires_at_ms,
        acquired: Bson::Document(doc! {"member": "member", "expires_at_ms": expires_at_ms}),
    }
}

#[test]
fn claim_and_checkpoint_keep_their_stored_form() {
    let claimed = held_claim_filter(claim(71));
    assert_eq!(
        claimed,
        doc! {
            "_id": "debt", "status": "pending", "claim_revision": 3_i64,
            "claim.member": "member", "claim.expires_at_ms": 71_i64,
            "$expr": {"$and": [
                {"$eq": ["$claim", {"$literal": {"member": "member", "expires_at_ms": 71_i64}}]},
                {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
            ]},
        }
    );
    let (filter, update) =
        cleanup_plan_write(claimed.clone(), "effect", None, doc! {"step": 1_i32});
    let mut first = claimed.clone();
    first.insert("home_cleanup_checkpoints.effect", doc! {"$ne": "effect"});
    assert_eq!(filter, first);
    assert_eq!(
        update,
        doc! {"$push": {"home_cleanup_checkpoints": {"effect": "effect", "plan": {"step": 1_i32}}}}
    );
    let stored = Some(doc! {"step": 1_i32});
    let (filter, update) =
        cleanup_plan_write(claimed.clone(), "effect", stored, doc! {"step": 2_i32});
    let mut next = claimed;
    next.insert(
        "home_cleanup_checkpoints",
        doc! {"$elemMatch": {"effect": "effect", "plan": {"step": 1_i32}}},
    );
    assert_eq!(filter, next);
    assert_eq!(
        update,
        doc! {"$set": {"home_cleanup_checkpoints.$.plan": {"step": 2_i32}}}
    );
}

fn refusal<T: std::fmt::Debug>(result: Result<T, WriterError>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn a_second_cleanup_plan_refuses_before_it_is_read() {
    let read = Cell::new(0);
    let plan = |row: &Document| {
        stored_cleanup_plan(
            row,
            "effect",
            |entry| {
                let effect = entry.get_str("effect");
                effect.map_err(|_| WriterError::Invalid("stored string"))
            },
            |plan| {
                read.set(read.get() + 1);
                plan.get_i32("step")
                    .map_err(|_| WriterError::Invalid("stored outbox payload"))
            },
        )
    };
    let entry = |effect: &str, step: i32| doc! {"effect": effect, "plan": {"step": step}};
    assert_eq!(plan(&doc! {}).unwrap(), None);
    let other = doc! {"home_cleanup_checkpoints": [entry("other", 1)]};
    assert_eq!(plan(&other).unwrap(), None);
    assert_eq!(read.get(), 0);
    let one = doc! {"home_cleanup_checkpoints": [entry("other", 1), entry("effect", 2)]};
    assert_eq!(plan(&one).unwrap(), Some(2));
    assert_eq!(read.get(), 1);

    let invalid = "outbox identity or payload is invalid: ";
    let twice = doc! {"home_cleanup_checkpoints": [
        entry("effect", 2), {"effect": "effect", "plan": "unread"},
    ]};
    assert_eq!(
        refusal(plan(&twice)),
        format!("{invalid}duplicate home cleanup checkpoint")
    );
    assert_eq!(read.get(), 2);
    for (stored, reason) in [
        (Bson::Int32(1), "home cleanup checkpoints"),
        (Bson::Null, "home cleanup checkpoints"),
        (vec![Bson::Int32(1)].into(), "home cleanup checkpoint"),
        (vec![Bson::Document(doc! {})].into(), "stored string"),
        (
            vec![Bson::Document(doc! {"effect": "effect"})].into(),
            "home cleanup plan",
        ),
        (
            vec![Bson::Document(doc! {"effect": "effect", "plan": {}})].into(),
            "stored outbox payload",
        ),
    ] {
        let row = doc! {"home_cleanup_checkpoints": stored};
        assert_eq!(refusal(plan(&row)), format!("{invalid}{reason}"));
    }
}

#[tokio::test]
async fn held_claim_reads_and_writes_only_its_own_row() {
    let (client, commands) = server(|name, _| match name {
        "find" => found([doc! {"_id": "row", "status": "failed"}]),
        "update" => matched(1),
        _ => accepted(),
    })
    .await;
    let database = client.database("fixture");
    let rows: Collection<Document> = database.collection("outbox_debts");
    let sandboxes: Collection<Document> = database.collection("sandboxes");
    let status = read_sandbox_status(&sandboxes, "sandbox", "owner").await;
    assert_eq!(
        status.unwrap().unwrap().get_str("status").unwrap(),
        "failed"
    );
    let claimed = held_claim_filter(claim(71));
    assert!(read_held_debt(&rows, claimed.clone())
        .await
        .unwrap()
        .is_some());
    let (filter, update) = cleanup_plan_write(claimed.clone(), "effect", None, doc! {});
    let changed = write_held_debt(&rows, filter.clone(), update.clone()).await;
    assert_eq!(changed.unwrap(), 1);

    let commands = commands.lock().unwrap();
    assert_eq!(commands.len(), 3);
    assert_eq!(
        commands[0].get_document("filter").unwrap(),
        &doc! {"_id": "sandbox", "owner": "owner"}
    );
    assert_eq!(
        commands[0].get_document("projection").unwrap(),
        &doc! {"status": 1}
    );
    assert_eq!(commands[1].get_document("filter").unwrap(), &claimed);
    let write = commands[2].get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(write.get_document("q").unwrap(), &filter);
    assert_eq!(write.get_document("u").unwrap(), &update);
    for command in commands.iter() {
        assert!(!command.contains_key("startTransaction"));
        assert!(!command.contains_key("autocommit"));
    }
}

#[tokio::test]
async fn a_second_bot_on_one_route_refuses() {
    for (rows, expected) in [
        (vec![], Ok(None)),
        (vec![doc! {"_id": "first"}], Ok(Some(doc! {"_id": "first"}))),
        (
            vec![doc! {"_id": "first"}, doc! {"_id": "second"}],
            Err("outbox identity or payload is invalid: duplicate stored channel route"),
        ),
    ] {
        let (client, commands) = server(move |name, _| match name {
            "find" => found(rows.clone()),
            _ => accepted(),
        })
        .await;
        let bots: Collection<Document> = client.database("fixture").collection("bots");
        let bot = read_channel_bot(&bots, "owner", "connection", "channel", "binding").await;
        match expected {
            Ok(expected) => assert_eq!(bot.unwrap(), expected),
            Err(reason) => assert_eq!(refusal(bot), reason),
        }
        let commands = commands.lock().unwrap();
        assert_eq!(commands[0].get_i64("limit").unwrap(), 2);
        assert_eq!(
            commands[0].get_document("filter").unwrap(),
            &doc! {
                "owner": "owner", "bot.request.connection_ref": "connection",
                "bot.resources.channel.channel_id": "channel",
                "bot.resources.channel.binding_id": "binding",
            }
        );
    }
}

#[tokio::test]
async fn a_connection_is_shared_by_any_other_live_bot() {
    for (rows, expected) in [(vec![], false), (vec![doc! {"_id": "bot"}], true)] {
        let (client, commands) = server(move |name, _| match name {
            "find" => found(rows.clone()),
            _ => accepted(),
        })
        .await;
        let bots: Collection<Document> = client.database("fixture").collection("bots");
        let retiring = ["first".to_owned(), "second".to_owned()];
        let shared = connection_shared(&bots, "owner", "connection", &retiring).await;
        assert_eq!(shared.unwrap(), expected);
        let commands = commands.lock().unwrap();
        assert_eq!(
            commands[0].get_document("filter").unwrap(),
            &doc! {
                "owner": "owner", "deleted": false, "bot.state": {"$ne": "deleted"},
                "bot.request.connection_ref": "connection",
                "bot.resources.channel.binding_id": {"$nin": ["first", "second"]},
            }
        );
        assert_eq!(
            commands[0].get_document("projection").unwrap(),
            &doc! {"_id": 1}
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn a_cleanup_plan_advances_only_under_the_unexpired_claim() {
    let (_client, database) = disposable("outbox_plan").await;
    let rows: Collection<Document> = database.collection("outbox_debts");
    let stored = |expires_at_ms: i64| {
        doc! {
            "_id": "debt", "status": "pending", "claim_revision": 3_i64,
            "claim": {"member": "member", "expires_at_ms": expires_at_ms},
        }
    };
    let save = |expires_at_ms: i64, prior: Option<i32>, next: i32| {
        cleanup_plan_write(
            held_claim_filter(claim(expires_at_ms)),
            "effect",
            prior.map(|step| doc! {"step": step}),
            doc! {"step": next},
        )
    };
    rows.insert_one(stored(1)).await.unwrap();
    let (filter, update) = save(1, None, 1);
    let expired = write_held_debt(&rows, filter, update).await;
    rows.replace_one(doc! {"_id": "debt"}, stored(i64::MAX))
        .await
        .unwrap();
    let mut counts = Vec::new();
    for (prior, next) in [(None, 1), (None, 1), (Some(2), 3), (Some(1), 2)] {
        let (filter, update) = save(i64::MAX, prior, next);
        counts.push(write_held_debt(&rows, filter, update).await.unwrap());
    }
    let row = read_held_debt(&rows, held_claim_filter(claim(i64::MAX))).await;
    database.drop().await.unwrap();
    assert_eq!(expired.unwrap(), 0);
    assert_eq!(counts, [1, 0, 0, 1]);
    assert_eq!(
        row.unwrap()
            .unwrap()
            .get_array("home_cleanup_checkpoints")
            .unwrap(),
        &vec![doc! {"effect": "effect", "plan": {"step": 2_i32}}.into()]
    );
}

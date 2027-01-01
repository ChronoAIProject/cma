use cma_core_store::{outbox_debt_storage::WriterError, outbox_debt_transaction::*};
use cma_kit_mongo::session::start_snapshot_transaction;
use cma_types::OutboxStatus;
use mongodb::{
    bson::{doc, Document},
    Collection,
};

use super::scripted_server::{accepted, failure, found, matched, server, Commands};

#[test]
fn a_new_debt_row_records_activation_only_when_pending() {
    let envelope = doc! {"_id": "debt", "kind": "credential_revoke"};
    assert_eq!(
        new_debt_row(
            envelope.clone(),
            Some(("seal", doc! {"owner_id": "owner"})),
            OutboxStatus::Pending,
            41,
        ),
        doc! {
            "_id": "debt", "kind": "credential_revoke", "seal": {"owner_id": "owner"},
            "status": "pending", "created_at_ms": 41_i64, "next_attempt_at_ms": 41_i64,
            "attempts": 0_i64, "pending_activated_at_ms": 41_i64,
        }
    );
    assert_eq!(
        new_debt_row(envelope, None, OutboxStatus::GuardPending, 42),
        doc! {
            "_id": "debt", "kind": "credential_revoke", "status": "guard_pending",
            "created_at_ms": 42_i64, "next_attempt_at_ms": 42_i64, "attempts": 0_i64,
        }
    );
    for (status, activated) in [
        (OutboxStatus::Pending, Some(43)),
        (OutboxStatus::GuardPending, None),
        (OutboxStatus::Settled, None),
        (OutboxStatus::DeadLetter, None),
    ] {
        assert_eq!(rules::first_activation(status, 43), activated);
        assert_eq!(
            new_debt_row(doc! {}, None, status, 43)
                .get_i64("pending_activated_at_ms")
                .ok(),
            activated
        );
    }
}

#[test]
fn debt_filters_keep_their_stored_form() {
    let guard = doc! {"_id": "guard", "op_fence": 7_i64};
    let prepared = doc! {"provider_identity": "provider", "request_digest": "digest"};
    assert_eq!(
        open_guard_filter(guard.clone(), &doc! {"prepared": prepared.clone()}),
        doc! {
            "_id": "guard", "op_fence": 7_i64, "status": "guard_pending",
            "guard_resolution": {"$exists": false}, "prepared": prepared,
        }
    );
    assert_eq!(
        open_guard_filter(guard.clone(), &doc! {"other": 1_i32}),
        doc! {
            "_id": "guard", "op_fence": 7_i64, "status": "guard_pending",
            "guard_resolution": {"$exists": false}, "prepared": {"$exists": false},
        }
    );
    assert_eq!(
        unlinked_guard_filter(guard, doc! {"kind": "guard_cleared_on_success"}),
        doc! {
            "_id": "guard", "op_fence": 7_i64, "status": "settled",
            "guard_resolution": {"kind": "guard_cleared_on_success"},
            "retirement_successor": {"$exists": false},
        }
    );
    assert_eq!(
        open_sandbox_filter("sandbox", "owner"),
        doc! {"_id": "sandbox", "owner": "owner", "status": {"$nin": ["retiring", "retired"]}}
    );
    assert_eq!(
        remaining_lease_filter(15_000),
        doc! {"$expr": {"$gt": [
            "$op_lease.lease_until_ms", {"$add": [{"$toLong": "$$NOW"}, 15_000_i64]},
        ]}}
    );
}

#[test]
fn guard_updates_keep_their_stored_form() {
    let resolution = doc! {"kind": "rollback_activated"};
    assert_eq!(
        guard_resolution_update(OutboxStatus::Settled, resolution.clone(), None),
        doc! {"$set": {"status": "settled", "guard_resolution": resolution.clone()}}
    );
    assert_eq!(
        guard_resolution_update(OutboxStatus::Pending, resolution.clone(), Some(51)),
        doc! {"$set": {
            "status": "pending", "guard_resolution": resolution,
            "next_attempt_at_ms": 51_i64, "pending_activated_at_ms": 51_i64,
        }}
    );
    assert_eq!(
        mint_dispatch_update(doc! {"provider_identity": "$provider"}, "member", 9),
        vec![doc! {"$set": {
            "prepared": {"$literal": {"provider_identity": "$provider"}},
            "mint_issuing_member": "member", "mint_issuing_fence": 9_i64,
            "mint_dispatched_at_ms": {"$toLong": "$$NOW"},
        }}]
    );
    assert_eq!(
        guard_successor_update(doc! {"key": "successor"}),
        doc! {"$set": {"retirement_successor": {"key": "successor"}}}
    );
}

fn sent(commands: &Commands) -> Vec<Document> {
    commands.lock().unwrap().clone()
}

fn name(command: &Document) -> &str {
    command.keys().next().unwrap()
}

fn sent_filter(command: &Document) -> &Document {
    command.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap()
        .get_document("q")
        .unwrap()
}

#[tokio::test]
async fn guard_steps_stay_in_the_original_session() {
    let (client, commands) = server(|name, _| match name {
        "find" => found([doc! {"_id": "row"}]),
        "update" => matched(1),
        "insert" => doc! {"ok": 1, "n": 1},
        _ => accepted(),
    })
    .await;
    let database = client.database("fixture");
    let debts: Collection<Document> = database.collection("outbox_debts");
    let sandboxes: Collection<Document> = database.collection("sandboxes");
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();

    let origin = read_row(&sandboxes, "sandbox", &mut session).await.unwrap();
    assert_eq!(origin, Some(doc! {"_id": "row"}));
    let parent = read_open_sandbox(&sandboxes, "sandbox", "owner", &mut session).await;
    assert!(parent.unwrap().is_some());
    insert_debt(&debts, doc! {"_id": "debt"}, &mut session)
        .await
        .unwrap();
    let filter = open_guard_filter(doc! {"_id": "debt"}, &Document::new());
    let dispatch = mint_dispatch_update(doc! {"provider_identity": "provider"}, "member", 7);
    let changed = write_debt(&debts, filter.clone(), dispatch.clone(), &mut session).await;
    assert_eq!(changed.unwrap(), 1);
    let mut rows = owner_debts(&debts, "owner", &mut session).await.unwrap();
    assert!(rows.next(&mut session).await.unwrap().is_ok());
    assert!(rows.next(&mut session).await.is_none());

    let before = sent(&commands);
    assert_eq!(
        before.iter().map(name).collect::<Vec<_>>(),
        ["find", "find", "insert", "update", "find"]
    );
    session.commit_transaction().await.unwrap();

    let all = sent(&commands);
    assert_eq!(all.len(), before.len() + 1);
    assert_eq!(name(&all[before.len()]), "commitTransaction");
    for (position, command) in all.iter().enumerate() {
        assert!(command.contains_key("lsid"));
        assert_eq!(command.get("lsid"), all[0].get("lsid"));
        assert!(command.contains_key("txnNumber"));
        assert_eq!(command.get("txnNumber"), all[0].get("txnNumber"));
        assert!(!command.get_bool("autocommit").unwrap());
        assert_eq!(command.contains_key("startTransaction"), position == 0);
    }
    assert_eq!(
        all[0].get_document("filter").unwrap(),
        &doc! {"_id": "sandbox"}
    );
    assert_eq!(
        all[1].get_document("filter").unwrap(),
        &open_sandbox_filter("sandbox", "owner")
    );
    assert_eq!(
        all[2].get_array("documents").unwrap(),
        &vec![doc! {"_id": "debt"}.into()]
    );
    assert_eq!(sent_filter(&all[3]), &filter);
    assert_eq!(
        all[3].get_array("updates").unwrap()[0]
            .as_document()
            .unwrap()
            .get_array("u")
            .unwrap(),
        &vec![dispatch[0].clone().into()]
    );
    assert_eq!(
        all[4].get_document("filter").unwrap(),
        &doc! {"owner_id": "owner"}
    );
}

#[tokio::test]
async fn a_debt_session_stays_in_the_callers_transaction() {
    let (client, commands) = server(|_, command| {
        let filter = command.get_document("filter").unwrap();
        match filter.get_str("owner_id") {
            Ok(_) => found([doc! {"_id": "first"}, doc! {"_id": "second"}]),
            Err(_) if filter == &doc! {"_id": "absent"} => found([]),
            Err(_) => found([doc! {"_id": "named"}]),
        }
    })
    .await;
    let rows: Collection<Document> = client.database("fixture").collection("outbox_debts");
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();

    let mut debts = DebtSession::new(&rows, &mut session);
    let mut owned = debts.owner_debts("owner").await.unwrap();
    let mut seen = Vec::new();
    while let Some(row) = owned.next(&mut debts).await.unwrap() {
        seen.push(row);
        let named = debts.read("named").await.unwrap();
        assert_eq!(named, Some(doc! {"_id": "named"}));
    }
    assert_eq!(seen, [doc! {"_id": "first"}, doc! {"_id": "second"}]);
    assert_eq!(debts.read("absent").await.unwrap(), None);

    let all = sent(&commands);
    let filters: Vec<_> = all
        .iter()
        .map(|command| command.get_document("filter").unwrap().clone())
        .collect();
    let named = doc! {"_id": "named"};
    assert_eq!(
        filters,
        [
            doc! {"owner_id": "owner"},
            named.clone(),
            named,
            doc! {"_id": "absent"}
        ]
    );
    for command in &all {
        assert_eq!(name(command), "find");
        assert_eq!(command.get("lsid"), all[0].get("lsid"));
        assert!(command.contains_key("lsid"));
        assert_eq!(command.get("txnNumber"), all[0].get("txnNumber"));
        assert!(!command.get_bool("autocommit").unwrap());
    }
}

#[tokio::test]
async fn an_open_sandbox_is_the_owners_and_not_retiring() {
    let (client, commands) = server(|name, _| match name {
        "find" => found([]),
        _ => accepted(),
    })
    .await;
    let sandboxes: Collection<Document> = client.database("fixture").collection("sandboxes");
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let parent = read_open_sandbox(&sandboxes, "sandbox", "other", &mut session).await;
    assert_eq!(parent.unwrap(), None);
    let commands = sent(&commands);
    assert_eq!(commands.len(), 1);
    assert_eq!(
        commands[0].get_document("filter").unwrap(),
        &doc! {"_id": "sandbox", "owner": "other", "status": {"$nin": ["retiring", "retired"]}}
    );
}

#[tokio::test]
async fn a_missed_or_failed_write_is_returned_and_never_repeated() {
    let (client, commands) = server(|name, _| match name {
        "update" => matched(0),
        "insert" => failure(112, true),
        _ => accepted(),
    })
    .await;
    let debts: Collection<Document> = client.database("fixture").collection("outbox_debts");
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let missed = write_debt(
        &debts,
        doc! {"_id": "debt"},
        doc! {"$set": {"status": "settled"}},
        &mut session,
    )
    .await;
    assert_eq!(missed.unwrap(), 0);
    let refused = insert_debt(&debts, doc! {"_id": "debt"}, &mut session).await;
    let Err(WriterError::Mongo(error)) = refused else {
        panic!("expected MongoDB's original error");
    };
    assert!(error.contains_label("TransientTransactionError"));
    let commands = sent(&commands);
    assert_eq!(
        commands.iter().map(name).collect::<Vec<_>>(),
        ["update", "insert"]
    );
}

#[tokio::test]
async fn a_debt_session_writes_in_the_callers_transaction() {
    let (client, commands) = server(|name, command| match name {
        "insert" => {
            let rows = command.get_array("documents").unwrap();
            match rows[0].as_document().unwrap().get_str("_id").unwrap() {
                "refused" => failure(112, true),
                _ => doc! {"ok": 1, "n": rows.len() as i32},
            }
        }
        _ => accepted(),
    })
    .await;
    let rows = client.database("fixture").collection("outbox_debts");
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();

    let first = doc! {"_id": "first"};
    let second = doc! {"_id": "second"};
    let mut debts = DebtSession::new(&rows, &mut session);
    debts
        .insert_all(vec![first.clone(), second.clone()])
        .await
        .unwrap();
    let refused = debts.insert_all(vec![doc! {"_id": "refused"}]).await;
    let Err(WriterError::Mongo(error)) = refused else {
        panic!("expected MongoDB's original error");
    };
    assert!(error.contains_label("TransientTransactionError"));
    let observed = sent(&commands);
    assert_eq!(
        observed.iter().map(name).collect::<Vec<_>>(),
        ["insert", "insert"]
    );
    assert_eq!(
        observed[0].get_array("documents").unwrap(),
        &[
            mongodb::bson::Bson::Document(first),
            mongodb::bson::Bson::Document(second)
        ],
    );
    for (index, command) in observed.iter().enumerate() {
        assert!(command.get_bool("ordered").unwrap());
        assert!(command.contains_key("lsid"));
        assert_eq!(command.get("lsid"), observed[0].get("lsid"));
        assert_eq!(command.get("txnNumber"), observed[0].get("txnNumber"));
        assert!(!command.get_bool("autocommit").unwrap());
        assert_eq!(command.contains_key("startTransaction"), index == 0);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn debt_steps_take_effect_only_with_the_original_transaction() {
    let (client, database) = super::outbox_authority_storage::disposable("outbox_steps").await;
    let debts: Collection<Document> = database.collection("outbox_debts");
    let sandboxes: Collection<Document> = database.collection("sandboxes");
    sandboxes
        .insert_one(doc! {"_id": "sandbox", "owner": "owner", "status": "provisioning"})
        .await
        .unwrap();
    sandboxes
        .insert_one(doc! {"_id": "retiring", "owner": "owner", "status": "retiring"})
        .await
        .unwrap();

    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let open = read_open_sandbox(&sandboxes, "sandbox", "owner", &mut session).await;
    let foreign = read_open_sandbox(&sandboxes, "sandbox", "other", &mut session).await;
    let retiring = read_open_sandbox(&sandboxes, "retiring", "owner", &mut session).await;
    let guard = doc! {"_id": "debt", "owner_id": "owner"};
    let row = new_debt_row(guard.clone(), None, OutboxStatus::GuardPending, 1);
    insert_debt(&debts, row, &mut session).await.unwrap();
    let prepared = doc! {"provider_identity": "$provider"};
    let unprepared = open_guard_filter(guard.clone(), &Document::new());
    let dispatch = mint_dispatch_update(prepared.clone(), "member", 7);
    let first = write_debt(&debts, unprepared.clone(), dispatch.clone(), &mut session).await;
    let second = write_debt(&debts, unprepared, dispatch, &mut session).await;
    let within = read_row(&debts, "debt", &mut session).await;
    let outside = debts.find_one(doc! {"_id": "debt"}).await;
    session.abort_transaction().await.unwrap();
    let aborted = debts.count_documents(doc! {}).await;
    database.drop().await.unwrap();

    assert!(open.unwrap().is_some());
    assert_eq!(foreign.unwrap(), None);
    assert_eq!(retiring.unwrap(), None);
    assert_eq!(first.unwrap(), 1);
    assert_eq!(second.unwrap(), 0);
    let within = within.unwrap().unwrap();
    assert_eq!(within.get_document("prepared").unwrap(), &prepared);
    assert!(within.get_i64("mint_dispatched_at_ms").unwrap() > 0);
    assert_eq!(outside.unwrap(), None);
    assert_eq!(aborted.unwrap(), 0);
}

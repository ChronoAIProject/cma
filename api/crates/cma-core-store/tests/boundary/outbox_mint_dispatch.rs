use cma_core_store::{
    guarded::TransitionOutcome, outbox_debt_transaction::read_row,
    outbox_debt_transaction::remaining_lease_filter, outbox_mint_dispatch::reserve_mint_dispatch,
};
use cma_kit_mongo::session::start_snapshot_transaction;
use mongodb::{
    bson::{doc, Document},
    Collection,
};

use super::scripted_server::{accepted, found, matched, names, server};

#[tokio::test]
async fn a_dispatch_reservation_joins_the_callers_transaction() {
    for (count, stored_fence, expected, sent_names) in [
        (1, 7_i64, TransitionOutcome::Applied, vec!["find", "update"]),
        (
            0,
            7,
            TransitionOutcome::Superseded,
            vec!["find", "update", "find"],
        ),
        (
            0,
            8,
            TransitionOutcome::StaleFence,
            vec!["find", "update", "find"],
        ),
    ] {
        let (client, commands) = server(move |name, _| match name {
            "find" => found([doc! {"_id": "sandbox", "op_lease": {"op_fence": stored_fence}}]),
            "update" => matched(count),
            _ => accepted(),
        })
        .await;
        let sandboxes: Collection<Document> = client.database("fixture").collection("sandboxes");
        let mut session = client.start_session().await.unwrap();
        start_snapshot_transaction(&mut session).await.unwrap();
        read_row(&sandboxes, "sandbox", &mut session).await.unwrap();
        let reserved =
            reserve_mint_dispatch(&sandboxes, "sandbox", 7, 15_000, "debt", &mut session).await;
        assert_eq!(reserved.unwrap(), expected);
        assert_eq!(names(&commands), sent_names);

        let commands = commands.lock().unwrap();
        for command in commands.iter() {
            assert_eq!(command.get("lsid"), commands[0].get("lsid"));
            assert!(command.contains_key("txnNumber"));
            assert_eq!(command.get("txnNumber"), commands[0].get("txnNumber"));
            assert!(!command.get_bool("autocommit").unwrap());
        }
        let write = commands[1].get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let filter = write.get_document("q").unwrap();
        assert_eq!(filter.get_str("_id").unwrap(), "sandbox");
        assert_eq!(filter.get_i64("op_lease.op_fence").unwrap(), 7);
        let conditions = filter.get_array("$and").unwrap();
        assert!(conditions.contains(&doc! {"status": "provisioning"}.into()));
        assert!(conditions.contains(&remaining_lease_filter(15_000).into()));
        assert_eq!(
            write.get_document("u").unwrap(),
            &doc! {"$set": {"mint_dispatch_guard_key": "debt"}}
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn only_a_current_lease_with_time_left_reserves_a_dispatch() {
    let (client, database) = super::outbox_authority_storage::disposable("outbox_mint").await;
    let sandboxes: Collection<Document> = database.collection("sandboxes");
    let sandbox = |id: &str, lease_until_ms: i64| {
        doc! {
            "_id": id, "status": "provisioning",
            "op_lease": {"op_fence": 7_i64, "lease_until_ms": lease_until_ms},
        }
    };
    sandboxes
        .insert_many([sandbox("held", i64::MAX), sandbox("late", 1)])
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let late = reserve_mint_dispatch(&sandboxes, "late", 7, 1_000, "debt", &mut session).await;
    let stale = reserve_mint_dispatch(&sandboxes, "held", 6, 1_000, "debt", &mut session).await;
    let held = reserve_mint_dispatch(&sandboxes, "held", 7, 1_000, "debt", &mut session).await;
    let named = doc! {"mint_dispatch_guard_key": {"$exists": true}};
    let outside = sandboxes.count_documents(named.clone()).await;
    session.abort_transaction().await.unwrap();
    let aborted = sandboxes.count_documents(named).await;
    database.drop().await.unwrap();

    assert_eq!(late.unwrap(), TransitionOutcome::Superseded);
    assert_eq!(stale.unwrap(), TransitionOutcome::StaleFence);
    assert_eq!(held.unwrap(), TransitionOutcome::Applied);
    assert_eq!(outside.unwrap(), 0);
    assert_eq!(aborted.unwrap(), 0);
}

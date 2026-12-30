use std::time::Duration;

use cma_core_store::command_interrupt_pickup::{
    pending_interrupts, project_rows, rules::evidence, PickupQuery, PickupSource,
};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::{bson::doc, Client};

#[tokio::test]
async fn empty_owner_scope_refuses_without_calling_the_clock_or_database() {
    let client = Client::with_uri_str("mongodb://localhost:27017")
        .await
        .unwrap();
    let commands = client.database("boundary").collection("commands");
    let (items, next) = pending_interrupts(
        PickupSource {
            commands: &commands,
            lane_collection: "lanes",
            schema_version: 1,
        },
        PickupQuery {
            owners: Some(Vec::new()),
            after: None,
            limit: 4,
            deadline: Duration::from_secs(1),
        },
        || panic!("empty scope must not read the clock"),
        || panic!("empty scope must not assemble a query"),
        |_| async { panic!("empty scope must not decode a row") },
    )
    .await
    .unwrap();
    assert!(items.is_empty());
    assert_eq!(next, None);
}

#[tokio::test]
async fn pickup_returns_fallback_rows_and_uses_the_last_scanned_coordinate() {
    let mut rows = [
        doc! {"_id": "one", "agent_id": "agt"},
        doc! {"_id": "two", "agent_id": "agt", "queue_deadline": "later"},
    ]
    .into_iter();
    let mut checks = Vec::new();
    let (items, next) = project_rows(
        &mut rows,
        2,
        1,
        |rows| async move {
            let row = rows.next();
            Ok((rows, row))
        },
        |row| {
            checks.push(row.get_str("_id").unwrap().to_owned());
            async { None }
        },
    )
    .await
    .unwrap();
    assert_eq!(checks, ["one", "two"]);
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert!(items
        .iter()
        .all(|item| item.interrupt && item.pending_interrupt.is_none()));
    assert_eq!(next, Some(("later".to_owned(), "two".to_owned())));

    let mut rows = [doc! {"_id": "one", "agent_id": "agt"}].into_iter();
    let refused = project_rows(
        &mut rows,
        1,
        1,
        |rows| async move {
            let row = rows.next();
            Ok((rows, row))
        },
        |_| async { panic!("the closing row needs a deadline before its command can be checked") },
    )
    .await;
    assert!(matches!(refused, Err(CommandLedgerError::Corrupt)));
}

#[test]
fn pickup_evidence_requires_both_the_command_and_lane() {
    assert_eq!(evidence(Some(7), Some(11)), Some((7, 11)));
    assert_eq!(evidence(None::<u64>, Some(11)), None);
    assert_eq!(evidence(Some(7), None::<u64>), None);
}

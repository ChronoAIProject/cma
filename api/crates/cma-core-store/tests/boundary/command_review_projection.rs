use cma_core_store::agent_commands::command_review::{index, project_page, rules::*};
use mongodb::bson::doc;

#[test]
fn only_open_dispatched_and_marked_commands_are_visible() {
    assert!(eligible(false, true, true));
    assert!(!eligible(true, true, true));
    assert!(!eligible(false, false, true));
    assert!(!eligible(false, true, false));
}

#[test]
fn marker_must_name_the_exact_dispatched_operation() {
    assert!(exact_operation(Some(8), Some(8)));
    assert!(!exact_operation(Some(7), Some(8)));
    assert!(!exact_operation(Some(-1), Some(u64::MAX)));
    assert!(!exact_operation(None, None));
}

#[test]
fn lookahead_skips_filtered_rows_using_the_last_scanned_order() {
    let rows = [doc! {"order": 5}, doc! {"order": 8}, doc! {"order": 9}];
    let mut scanned = Vec::new();
    let result = project_page(&rows, 2, |row| {
        let order = row.get_i32("order").unwrap() as u64;
        scanned.push(order);
        Ok::<_, ()>((order, (order == 5).then_some("visible")))
    })
    .unwrap();
    assert_eq!(scanned, [5, 8]);
    assert_eq!(result.items, ["visible"]);
    assert_eq!(result.next.as_deref(), Some("8"));
    assert_eq!(resume(2, 2, Some(8)), None);
}

#[test]
fn index_keeps_its_name_and_owner_qualified_key_order() {
    let index = index();
    assert_eq!(
        index.get_str("name").unwrap(),
        "agent_command_dispatched_owner_review"
    );
    let key = index.get_document("key").unwrap();
    assert_eq!(
        key,
        &doc! {"agent_id": 1, "record.receipt.envelope.owner.subject": 1, "agent_order": 1}
    );
    assert_eq!(
        key.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "agent_id",
            "record.receipt.envelope.owner.subject",
            "agent_order"
        ]
    );
    let partial = index.get_document("partialFilterExpression").unwrap();
    assert_eq!(
        partial
            .get_str("record.receipt.envelope.owner.kind")
            .unwrap(),
        "person"
    );
    assert_eq!(
        partial
            .get_i32("command_reconciliation_block_v1.version")
            .unwrap(),
        1
    );
    assert!(partial
        .get_bool("command_reconciliation_block_v1.parked")
        .unwrap());
    assert_eq!(
        partial
            .get_str("command_reconciliation_block_v1.reason")
            .unwrap(),
        "invalid_evidence"
    );
    assert_eq!(
        partial,
        &doc! {
            "record.receipt.envelope.owner.kind": "person",
            "status": {"$in": ["running", "in_progress", "waiting_action"]},
            "response_id": {"$type": "string"},
            "command_reconciliation_block_v1.version": 1,
            "command_reconciliation_block_v1.parked": true,
            "command_reconciliation_block_v1.reason": "invalid_evidence",
        }
    );
}

#[test]
fn query_examines_each_row_in_the_bounded_prefix() {
    let rows = [doc! {"order": 5}, doc! {"order": 8}, doc! {"order": 9}];
    let mut examined = Vec::new();
    let error = project_page(&rows, 2, |row| {
        let order = row.get_i32("order").unwrap();
        examined.push(order);
        if order == 8 {
            return Err("invalid row");
        }
        Ok((5, Some(order)))
    });
    assert!(matches!(error, Err("invalid row")));
    assert_eq!(examined, [5, 8]);
    assert_eq!(scan_count(3, 4), 3);
    assert_eq!(scan_count(5, 4), 4);
    assert_eq!(scan_count(0, 4), 0);
}

//! Progress rows, proof budgets and scan positions of the stale-turn discovery.

use cma_core_store::stale_turns::{
    positive,
    progress::{projection, Progress},
    proof_budget::ProofBudget,
    rules::{
        budget_charge, budget_transfer_cap, lane_page, lane_status, last_page, other_lane,
        owned_after, owned_page, owned_step, owned_wraps, point_read, point_row, scan_claim,
        scan_lease, scan_move, stored_lane, transfer_plan, BudgetCharge, Lane, OwnedStep,
        OwnedWraps, PointRow, ScanClaim,
    },
    scan::{OwnedPosition, Page, Position, ScanStore},
    ScanError,
};
use layer2_core::{ids::AgentCommandId, sandbox::store::SandboxStoreError, seconds_from_rfc3339};
use mongodb::bson::{doc, Document};

const START: &str = "2026-01-01T00:00:00Z";
const LATER: &str = "2026-01-01T00:14:00Z";
const NOW: &str = "2026-01-01T00:16:00Z";
const MIB: i64 = 1024 * 1024;

fn started() -> Document {
    doc! {
        "seq": 2_i64, "at": START, "kind": "turn_started",
        "turn": 2_i64, "origin": "command:cmd_example",
    }
}

fn read(rows: &[Document]) -> Result<Progress, ScanError> {
    let mut progress = Progress::new(2, &AgentCommandId("cmd_example".into()));
    for row in rows {
        progress.observe(row)?;
    }
    Ok(progress)
}

fn quiet(rows: &[Document], head: u64) -> Result<u64, &'static str> {
    read(rows)
        .unwrap()
        .finish(head, seconds_from_rfc3339(NOW).unwrap())
}

#[test]
fn each_failure_keeps_its_public_name() {
    let database = ScanError::Mongo(mongodb::error::Error::custom("private host"));
    let evidence = ScanError::Evidence(SandboxStoreError::Conflict);
    assert_eq!(ScanError::Invalid.outcome(), "invalid_scan_state");
    assert_eq!(ScanError::ProofBudget.outcome(), "proof_byte_budget");
    assert_eq!(database.outcome(), "database_unavailable");
    assert_eq!(evidence.outcome(), "evidence_unavailable");
}

#[test]
fn only_a_number_above_zero_is_read() {
    let row = doc! {
        "small": 7_i32, "large": i64::MAX, "zero": 0_i64, "negative": -1_i32,
        "text": "7", "real": 7.0, "null": null,
    };
    assert_eq!(positive(&row, "small"), Some(7));
    assert_eq!(positive(&row, "large"), Some(i64::MAX as u64));
    for field in ["zero", "negative", "text", "real", "null", "absent"] {
        assert_eq!(positive(&row, field), None, "{field}");
    }
}

#[test]
fn a_row_moves_the_turn_only_in_order_and_for_its_command() {
    let message = doc! {"seq": 3_i64, "at": LATER, "kind": "agent_message"};
    assert_eq!(quiet(&[started(), message.clone()], 3), Ok(120));
    for (field, value) in [
        ("seq", doc! {"seq": 4_i64}),
        ("kind", doc! {"kind": null}),
        ("at", doc! {"at": "yesterday"}),
    ] {
        let mut row = message.clone();
        row.extend(value);
        assert!(
            matches!(read(&[started(), row]), Err(ScanError::Invalid)),
            "{field}"
        );
    }
    for change in [
        doc! {"turn": 3_i64},
        doc! {"origin": "command:cmd_other"},
        doc! {"kind": "agent_message"},
    ] {
        let mut row = started();
        row.extend(change);
        assert_eq!(quiet(&[row], 2), Err("identity_changed"));
    }
    let restarted = doc! {"seq": 3_i64, "at": LATER, "kind": "turn_started", "turn": 3_i64};
    assert_eq!(quiet(&[started(), restarted], 3), Err("identity_changed"));
    let other_result = doc! {"seq": 3_i64, "at": LATER, "kind": "turn_failed", "turn": 1_i64};
    assert_eq!(quiet(&[started(), other_result], 3), Ok(960));
}

#[test]
fn a_turn_is_quiet_only_after_its_whole_history() {
    let tool = |seq: i64, status: &str| {
        doc! {"seq": seq, "at": START, "kind": "tool_call_updated", "call": "a", "status": status}
    };
    assert_eq!(quiet(&[], 2), Err("history_unavailable"));
    assert_eq!(quiet(&[started()], 3), Err("history_unavailable"));
    assert_eq!(quiet(&[started()], u64::MAX), Err("history_unavailable"));
    assert_eq!(quiet(&[started()], 2), Ok(960));
    assert_eq!(
        quiet(&[started(), tool(3, "running")], 3),
        Err("tool_active")
    );
    for ended in ["completed", "failed", "cancelled"] {
        let rows = [started(), tool(3, "running"), tool(4, ended)];
        assert_eq!(quiet(&rows, 4), Ok(960), "{ended}");
    }
    let unnamed =
        doc! {"seq": 3_i64, "at": START, "kind": "tool_call_started", "status": "running"};
    assert!(matches!(
        read(&[started(), unnamed]),
        Err(ScanError::Invalid)
    ));
    let gap = doc! {"seq": 3_i64, "at": LATER, "kind": "conversation_gap"};
    let result = doc! {"seq": 4_i64, "at": LATER, "kind": "turn_completed", "turn": 2_i64};
    assert_eq!(quiet(&[started(), gap.clone()], 3), Err("output_gap"));
    assert_eq!(
        quiet(&[started(), gap, result.clone()], 4),
        Err("canonical_result")
    );
    let late_gap = doc! {"seq": 5_i64, "at": LATER, "kind": "conversation_gap"};
    let filler = doc! {"seq": 3_i64, "at": LATER, "kind": "usage_updated"};
    assert_eq!(
        quiet(&[started(), filler, result, late_gap], 5),
        Err("canonical_result")
    );
    let ahead = read(&[started()]).unwrap();
    assert_eq!(ahead.finish(2, 0), Err("clock_mismatch"));
}

#[test]
fn a_charge_never_spends_more_than_the_budget() {
    let budget = ProofBudget::default();
    let shared = budget.clone();
    assert!(matches!(budget.charge(0), Err(ScanError::Invalid)));
    assert!(matches!(budget.charge(-1), Err(ScanError::Invalid)));
    assert!(matches!(
        budget.charge_row(&doc! {"proof_bytes": "9"}),
        Err(ScanError::Invalid)
    ));
    assert_eq!(budget.remaining(), MIB);
    budget.charge_row(&doc! {"proof_bytes": 24_i32}).unwrap();
    shared.charge(MIB - 25).unwrap();
    assert_eq!(budget.remaining(), 1);
    budget.charge(1).unwrap();
    assert_eq!(budget.remaining(), 0);
    let short = ProofBudget::default();
    assert!(matches!(short.charge(MIB + 1), Err(ScanError::ProofBudget)));
    assert_eq!(short.remaining(), 0);
    assert_eq!(
        budget_charge(0, i64::MAX),
        BudgetCharge::Exhausted { left: 0 }
    );
}

#[test]
fn an_oversized_row_empties_the_budget() {
    let budget = ProofBudget::default();
    let row = doc! {"proof_bytes": 10_i32, "evidence": {"value": 1_i32}};
    assert_eq!(budget.take_row(row).unwrap(), doc! {"value": 1_i32});
    assert_eq!(budget.remaining(), MIB - 10);
    for (cap, sent) in [(5, 5), (MIB, MIB - 10)] {
        assert_eq!(
            budget.projection(cap),
            doc! {
                "_id": 0,
                "proof_bytes": {"$bsonSize": "$$ROOT"},
                "evidence": {"$cond": [
                    {"$lte": [{"$bsonSize": "$$ROOT"}, sent]}, "$$ROOT", "$$REMOVE",
                ]},
            }
        );
    }
    assert_eq!(budget_transfer_cap(4, 4), 4);
    assert!(matches!(
        budget.take_row(doc! {"proof_bytes": 11_i32}),
        Err(ScanError::ProofBudget)
    ));
    assert_eq!(budget.remaining(), 0);
}

#[test]
fn a_stored_lane_is_read_only_from_its_exact_name() {
    for lane in [Lane::InProgress, Lane::WaitingAction] {
        let name = lane_status(lane);
        assert_eq!(stored_lane(name), Some(lane));
        let position: Position =
            mongodb::bson::deserialize_from_document(doc! {"lane": name, "after": "cmd_a"})
                .unwrap();
        assert_eq!(
            (position.lane, position.after.as_deref()),
            (lane, Some("cmd_a"))
        );
    }
    let first: Position = mongodb::bson::deserialize_from_document(doc! {}).unwrap();
    assert_eq!((first.lane, first.after), (Lane::InProgress, None));
    for name in ["", "InProgress", "in_progress ", "completed"] {
        assert_eq!(stored_lane(name), None);
        assert!(
            mongodb::bson::deserialize_from_document::<Position>(doc! {"lane": name}).is_err(),
            "{name}"
        );
    }
}

#[test]
fn a_scan_lease_has_one_holder_at_every_moment() {
    let lease = scan_lease();
    assert_eq!((lease.take, lease.keep), ("$lte", "$gt"));
    assert_eq!(lease.milliseconds, 29_000);
}

#[test]
fn a_claim_needs_our_schema_and_our_token() {
    assert_eq!(
        scan_claim(Some(1), 1, Some("ours"), "ours"),
        ScanClaim::Held
    );
    assert_eq!(
        scan_claim(Some(1), 1, Some("theirs"), "ours"),
        ScanClaim::Other
    );
    assert_eq!(scan_claim(Some(1), 1, None, "ours"), ScanClaim::Other);
    assert_eq!(
        scan_claim(Some(2), 1, Some("ours"), "ours"),
        ScanClaim::Invalid
    );
    assert_eq!(
        scan_claim(None, 1, Some("ours"), "ours"),
        ScanClaim::Invalid
    );
}

#[test]
fn the_scan_continues_after_the_last_examined_row() {
    let position = |lane, eof, examined| {
        let next = scan_move(lane, eof, examined, Some("a"));
        (next.lane, next.after, next.wrapped)
    };
    let (first, second) = (Lane::InProgress, Lane::WaitingAction);
    assert_eq!(position(first, true, Some("b")), (second, None, false));
    assert_eq!(position(second, true, None), (first, None, true));
    assert_eq!(
        position(second, false, Some("b")),
        (second, Some("b"), false)
    );
    assert_eq!(position(second, false, None), (second, Some("a"), false));
    let page = lane_page(second, Some("b"));
    assert_eq!(page.status, "waiting_action");
    assert_eq!((page.after, page.limit), (Some(("$gt", "b")), -128));
    assert_eq!(lane_page(first, None).after, None);
    assert_eq!((last_page(127), last_page(128)), (true, false));
}

fn page(rows: &[(&str, i64)], eof: bool) -> Page {
    let rows = rows
        .iter()
        .map(|(agent, order)| doc! {"agent_id": agent, "agent_order": order});
    Page {
        rows: rows.collect(),
        eof,
    }
}

#[test]
fn an_owned_lane_continues_after_the_last_examined_row() {
    let rows = page(&[("agt_a", 1), ("agt_a", 2)], true);
    let mut position = OwnedPosition::default();
    position.advance(Lane::InProgress, &rows, 1).unwrap();
    position.advance(Lane::InProgress, &rows, 0).unwrap();
    position.advance(Lane::InProgress, &rows, 9).unwrap();
    position.advance(Lane::InProgress, &rows, 2).unwrap();
    let small = Page {
        rows: vec![doc! {"agent_id": "agt_a", "agent_order": 3_i32}],
        eof: false,
    };
    position.advance(Lane::WaitingAction, &small, 1).unwrap();
    for row in [doc! {"agent_order": 1_i64}, doc! {"agent_id": "agt_a"}] {
        let broken = Page {
            rows: vec![row],
            eof: false,
        };
        assert!(matches!(
            position.advance(Lane::InProgress, &broken, 1),
            Err(ScanError::Invalid)
        ));
    }
    assert_eq!(owned_step(true, 2, 2), OwnedStep::Restart);
    assert_eq!(owned_step(true, 0, 0), OwnedStep::Restart);
    assert_eq!(owned_step(true, 1, 2), OwnedStep::After { row: 0 });
    assert_eq!(owned_step(false, 2, 2), OwnedStep::After { row: 1 });
    assert_eq!(owned_step(false, 0, 2), OwnedStep::Stay);
    assert_eq!(owned_step(true, 9, 2), OwnedStep::Stay);
    let after = owned_after("agt_a", 2);
    assert_eq!(after.later_agent, ("$gt", "agt_a"));
    assert_eq!((after.same_agent, after.later_order), ("agt_a", ("$gt", 2)));
}

#[test]
fn a_traversal_ends_only_after_both_lanes() {
    let mut position = OwnedPosition::default();
    let read = [
        position.next_lane(),
        position.next_lane(),
        position.next_lane(),
    ];
    assert_eq!(
        read,
        [Lane::InProgress, Lane::WaitingAction, Lane::InProgress]
    );
    assert_eq!(other_lane(Lane::WaitingAction), Lane::InProgress);
    let wraps = |in_progress, waiting_action, lane, step| {
        let OwnedWraps {
            in_progress,
            waiting_action,
            complete,
        } = owned_wraps(in_progress, waiting_action, lane, step);
        (in_progress, waiting_action, complete)
    };
    let (first, second) = (Lane::InProgress, Lane::WaitingAction);
    assert_eq!(
        wraps(false, false, first, OwnedStep::Restart),
        (true, false, false)
    );
    assert_eq!(
        wraps(true, false, first, OwnedStep::Restart),
        (true, false, false)
    );
    assert_eq!(
        wraps(true, false, second, OwnedStep::Stay),
        (true, false, false)
    );
    assert_eq!(
        wraps(true, false, second, OwnedStep::Restart),
        (false, false, true)
    );
    assert_eq!(
        wraps(false, true, first, OwnedStep::Restart),
        (false, false, true)
    );
}

#[test]
fn an_owned_page_without_an_agent_reads_nothing() {
    for lane in [Lane::InProgress, Lane::WaitingAction] {
        assert_eq!(owned_page(0, lane, None), None);
        assert_eq!(owned_page(0, lane, Some(("agt_a", 2))), None);
        let first = owned_page(1, lane, None).unwrap();
        assert_eq!((first.status, first.after), (lane_status(lane), None));
        let next = owned_page(9, lane, Some(("agt_a", 2))).unwrap();
        assert_eq!(next.after, Some(owned_after("agt_a", 2)));
        assert_eq!((first.limit, next.limit), (-128, -128));
    }
}

#[tokio::test]
async fn an_empty_owner_page_ends_the_lane_without_the_server() {
    let client = mongodb::Client::with_uri_str(
        "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50",
    )
    .await
    .unwrap();
    let rows = client.database("stale_fixture").collection("rows");
    let store = ScanStore {
        state: &rows,
        agent_commands: &rows,
        document_schema_version: 1,
    };
    let position = OwnedPosition::default();
    let page = store
        .owned_page(&[], &position, Lane::InProgress)
        .await
        .unwrap();
    assert!(page.eof && page.rows.is_empty());
    let agents = [layer2_core::ids::AgentId::generate()];
    let read = store.owned_page(&agents, &position, Lane::InProgress).await;
    assert!(matches!(read, Err(ScanError::Mongo(_))));
    assert!(matches!(store.claim().await, Err(ScanError::Mongo(_))));
}

#[test]
fn a_point_read_is_limited_and_charged_only_inside_a_budget() {
    for snapshot in [false, true] {
        let plain = point_read(snapshot, None, 7);
        assert_eq!((plain.snapshot, plain.transfer), (snapshot, None));
        for (remaining, cap) in [(0, 0), (6, 6), (7, 7), (8, 7)] {
            let read = point_read(snapshot, Some(remaining), 7);
            assert_eq!(read.snapshot, snapshot);
            assert_eq!(read.transfer, Some(transfer_plan(remaining, 7)));
            assert_eq!(read.transfer.unwrap().cap, cap);
        }
    }
    assert_eq!(point_row(None::<u8>, None::<u8>), PointRow::Missing);
    assert_eq!(point_row(Some(1), None::<u8>), PointRow::Missing);
    assert_eq!(point_row(None::<u8>, Some(2)), PointRow::Plain(2));
    assert_eq!(point_row(Some(1), Some(2)), PointRow::Charged(1, 2));
}

#[tokio::test]
async fn a_writer_scope_returns_the_result_of_its_work() {
    let budget = ProofBudget::default();
    let shared = budget.clone();
    let result = budget
        .with_writer(async move { shared.charge(4).map(|()| 7) })
        .await;
    assert_eq!(result.unwrap(), 7);
    assert_eq!(budget.remaining(), MIB - 4);
}

#[test]
fn a_progress_row_returns_only_bounded_texts() {
    let row = projection();
    let gate = |path: &str, max_bytes: i32| {
        doc! {"$cond": [
            {"$eq": [{"$type": path}, "string"]},
            {"$cond": [{"$lte": [{"$strLenBytes": path}, max_bytes]}, path, null]},
            null,
        ]}
    };
    let expected = doc! {
        "_id": 0,
        "proof_bytes": {"$bsonSize": "$$ROOT"},
        "seq": 1,
        "at": gate("$record.appended_at", 64),
        "kind": gate("$record.kind.type", 64),
        "turn": "$record.kind.turn_sequence",
        "origin": gate("$record.kind.origin_key", 256),
        "call": gate("$record.kind.call_id", 256),
        "status": gate("$record.kind.status", 64),
        "approval": gate("$record.kind.approval_id", 256),
    };
    assert_eq!(row, expected);
}

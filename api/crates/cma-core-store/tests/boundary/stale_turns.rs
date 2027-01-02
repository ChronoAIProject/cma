//! Rows of a turn, the pace of its checks and scan positions of the stale-turn discovery.

use cma_core_store::stale_turns::{
    positive,
    progress::{fields, TurnReading},
    rules::{
        check_rest, history_page, history_settles, holding_work, lane_page, lane_status, last_page,
        open_after, other_lane, owned_after, owned_page, owned_step, owned_wraps, same_turn,
        scan_claim, scan_lease, scan_move, stored_lane, work_after, Lane, OpenWork, OwnedStep,
        OwnedWraps, ProgressHold, ProgressState, RowChange, ScanClaim, TurnKey,
    },
    scan::{OwnedPosition, Page, Position, ScanStore},
    ScanError,
};
use layer2_core::{
    ids::AgentCommandId, sandbox::store::SandboxStoreError, seconds_from_rfc3339, AgentId,
};
use mongodb::bson::{doc, serialize_to_raw_document_buf, Document, RawDocumentBuf};

const START: &str = "2026-01-01T00:00:00Z";
const LATER: &str = "2026-01-01T00:14:00Z";
const NOW: &str = "2026-01-01T00:16:00Z";
const MIB: usize = 1024 * 1024;
const TURN: TurnKey<'static> = TurnKey {
    agent: "agt_example",
    command: "cmd_example",
    turn: 2,
};

fn started() -> Document {
    doc! {
        "seq": 2_i64, "at": START, "kind": "turn_started",
        "turn": 2_i64, "origin": "command:cmd_example",
    }
}

fn unread() -> TurnReading {
    TurnReading::new(
        &AgentId(TURN.agent.into()),
        TURN.turn,
        &AgentCommandId(TURN.command.into()),
    )
}

fn read(rows: &[Document]) -> Result<TurnReading, ScanError> {
    let mut reading = unread();
    for row in rows {
        reading.observe(row)?;
    }
    Ok(reading)
}

fn quiet(rows: &[Document], head: u64) -> Result<u64, &'static str> {
    read(rows)
        .unwrap()
        .finish(head, seconds_from_rfc3339(NOW).unwrap(), false)
}

#[test]
fn each_failure_keeps_its_public_name() {
    let database = ScanError::Mongo(mongodb::error::Error::custom("private host"));
    let evidence = ScanError::Evidence(SandboxStoreError::Conflict);
    assert_eq!(ScanError::Invalid.outcome(), "invalid_scan_state");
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
    assert_eq!(
        quiet(&[started(), other_result], 3),
        Err("identity_changed")
    );
}

#[test]
fn an_open_approval_holds_the_turn_until_it_is_answered() {
    let row = |seq: i64, kind: &str, approval: &str| {
        doc! {"seq": seq, "at": START, "kind": kind, "approval": approval}
    };
    let asked = row(3, "approval_requested", "one");
    let held = Err("approval_pending");
    assert_eq!(quiet(&[started(), asked.clone()], 3), held);
    let other = row(4, "approval_resolved", "two");
    assert_eq!(quiet(&[started(), asked.clone(), other], 4), held);
    let answered = row(4, "approval_resolved", "one");
    assert_eq!(quiet(&[started(), asked, answered], 4), Ok(960));
    for kind in ["approval_requested", "approval_resolved"] {
        let unnamed = doc! {"seq": 3_i64, "at": START, "kind": kind};
        let read = read(&[started(), unnamed]);
        assert!(matches!(read, Err(ScanError::Invalid)), "{kind}");
    }
}

#[test]
fn only_a_later_answer_closes_an_approval() {
    use std::collections::BTreeSet;
    for (rows, open) in [
        (&[][..], &[][..]),
        (&[("ask", "one")], &["one"]),
        (&[("answer", "one")], &[]),
        (&[("ask", "one"), ("answer", "one")], &[]),
        (&[("answer", "one"), ("ask", "one")], &["one"]),
        (&[("ask", "one"), ("ask", "one"), ("answer", "one")], &[]),
        (
            &[("ask", "one"), ("answer", "one"), ("ask", "one")],
            &["one"],
        ),
        (
            &[("ask", "one"), ("ask", "two"), ("answer", "two")],
            &["one"],
        ),
        (
            &[
                ("ask", "one"),
                ("ask", "two"),
                ("ask", "three"),
                ("answer", "one"),
            ],
            &["three", "two"],
        ),
    ] {
        let (mut tools, mut approvals) = (Vec::new(), Vec::new());
        let mut history = vec![started()];
        // The set of open approvals is the plain meaning of these rows.
        let mut set = BTreeSet::new();
        for (kind, id) in rows {
            let asked = *kind == "ask";
            let change = if asked {
                RowChange::Ask(id)
            } else {
                RowChange::Answer(id)
            };
            work_after(&mut tools, &mut approvals, change);
            if asked {
                set.insert(*id);
            } else {
                set.remove(id);
            }
            let kind = if asked {
                "approval_requested"
            } else {
                "approval_resolved"
            };
            let seq = 2 + history.len() as i64;
            history.push(doc! {"seq": seq, "at": START, "kind": kind, "approval": *id});
        }
        let names: BTreeSet<&str> = approvals.iter().map(String::as_str).collect();
        assert_eq!(names, set, "{rows:?}");
        assert_eq!(approvals.len(), open.len(), "{rows:?}");
        assert!(tools.is_empty() && names.iter().eq(open), "{rows:?}");
        let held = if open.is_empty() {
            Ok(960)
        } else {
            Err("approval_pending")
        };
        assert_eq!(quiet(&history, 1 + history.len() as u64), held, "{rows:?}");
    }
    let mut running = vec!["a".to_owned(), "b".to_owned()];
    open_after(&mut running, "a", false);
    open_after(&mut running, "c", false);
    open_after(&mut running, "b", true);
    assert_eq!(running, ["b"]);
}

#[test]
fn a_requested_stop_ends_the_wait_for_a_tool() {
    let tool = doc! {
        "seq": 3_i64, "at": START, "kind": "tool_call_started", "call": "a", "status": "pending",
    };
    let now = seconds_from_rfc3339(NOW).unwrap();
    let running = read(&[started(), tool.clone()]).unwrap();
    assert_eq!(running.finish(3, now, false), Err("tool_active"));
    assert_eq!(running.finish(3, now, true), Ok(960));
    // The Stop changes nothing for a row that is missing, an approval or an end.
    assert_eq!(running.finish(4, now, true), Err("history_unavailable"));
    for (kind, hold) in [
        ("approval_requested", "approval_pending"),
        ("conversation_gap", "output_gap"),
    ] {
        let row = doc! {"seq": 4_i64, "at": START, "kind": kind, "approval": "one"};
        let held = read(&[started(), tool.clone(), row]).unwrap();
        assert_eq!(held.finish(4, now, true), Err(hold), "{kind}");
    }
    let open = OpenWork {
        tools: 2,
        approvals: 3,
    };
    assert_eq!(holding_work(open, false), open);
    assert_eq!(holding_work(open, true), OpenWork { tools: 0, ..open });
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
    assert_eq!(ahead.finish(2, 0, false), Err("clock_mismatch"));
}

/// The turn ends only on its own rows, all of them read, and not while an approval is open.
#[test]
fn a_turn_settles_only_on_its_own_complete_history() {
    let asked = doc! {"seq": 3_i64, "at": LATER, "kind": "approval_requested", "approval": "a"};
    let answered = doc! {"seq": 4_i64, "at": LATER, "kind": "approval_resolved", "approval": "a"};
    let ended = doc! {"seq": 3_i64, "at": LATER, "kind": "turn_completed", "turn": 2_i64};
    let gap = doc! {"seq": 3_i64, "at": LATER, "kind": "conversation_gap"};
    let whole = read(&[started(), asked.clone(), answered]).unwrap();
    assert!(whole.settles(TURN, 4));
    for head in [0, 1, 2, 3, 5, u64::MAX] {
        assert!(!whole.settles(TURN, head), "{head}");
    }
    let others = [
        TurnKey {
            agent: "agt_other",
            ..TURN
        },
        TurnKey {
            command: "cmd_other",
            ..TURN
        },
        TurnKey { turn: 3, ..TURN },
    ];
    for other in others {
        assert!(whole.is_of(TURN) && !whole.is_of(other), "{other:?}");
        assert!(!same_turn(TURN, other) && !same_turn(other, TURN));
        assert!(!whole.settles(other, 4), "{other:?}");
    }
    for (row, head) in [(asked, 3), (ended, 3), (gap, 3)] {
        let open = read(&[started(), row.clone()]).unwrap();
        assert!(!open.settles(TURN, head), "{row}");
    }
    assert!(!unread().settles(TURN, 1) && !unread().settles(TURN, 2));

    let state = ProgressState {
        turn: 2,
        next: 5,
        latest_at: 0,
        hold: None,
    };
    let none = OpenWork {
        tools: 0,
        approvals: 0,
    };
    assert!(history_settles(TURN, state, none, TURN, 4));
    let other_state = ProgressState { turn: 3, ..state };
    assert!(!history_settles(TURN, other_state, none, TURN, 4));
    let held = ProgressState {
        hold: Some(ProgressHold::OutputGap),
        ..state
    };
    assert!(!history_settles(TURN, held, none, TURN, 4));
    let waiting = OpenWork {
        approvals: 1,
        ..none
    };
    assert!(!history_settles(TURN, state, waiting, TURN, 4));
}

#[test]
fn a_page_goes_on_after_the_last_row_that_was_read() {
    let page = history_page(None, 7, 900).unwrap();
    assert_eq!((page.first, page.last, page.limit), (7, 900, -128));
    assert_eq!(history_page(Some(6), 7, 900), Some(page));
    assert_eq!(history_page(Some(7), 7, 900), None);
    assert!(history_page(None, 7, 7).is_some());
    let last = i64::MAX as u64;
    assert!(history_page(None, 7, last).is_some());
    for (next, head) in [(8, 7), (1, 0), (7, last + 1), (u64::MAX, u64::MAX)] {
        assert_eq!(history_page(None, next, head), None, "{next}");
    }

    // A later check goes on with the kept reading and comes to the same end.
    let rows: Vec<_> = (3..300_i64)
        .map(|seq| match seq % 3 {
            0 => doc! {"seq": seq, "at": START, "kind": "tool_call_started", "call": "a", "status": "running"},
            1 => doc! {"seq": seq, "at": LATER, "kind": "tool_call_updated", "call": "a", "status": "completed"},
            _ => doc! {"seq": seq, "at": START, "kind": "agent_message"},
        })
        .collect();
    let now = seconds_from_rfc3339(NOW).unwrap();
    let mut reading = unread();
    assert_eq!(reading.next_page(None, 299).unwrap().first, 2);
    reading.observe(&started()).unwrap();
    for (number, row) in rows.iter().enumerate() {
        let page = reading.next_page(Some(2), 299).unwrap();
        assert_eq!((page.first, page.last), (number as i64 + 3, 299));
        assert_eq!(reading.finish(299, now, false), Err("history_unavailable"));
        reading.observe(row).unwrap();
        // The same row never counts twice.
        assert!(matches!(reading.observe(row), Err(ScanError::Invalid)));
    }
    assert_eq!(reading.next_page(Some(2), 299), None);
    assert_eq!(reading.finish(299, now, false), Ok(120));
    assert!(reading.settles(TURN, 299));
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
fn a_progress_row_returns_only_bounded_texts() {
    let row = fields();
    let gate = |path: &str, max_bytes: i32| {
        doc! {"$cond": [
            {"$eq": [{"$type": path}, "string"]},
            {"$cond": [{"$lte": [{"$strLenBytes": path}, max_bytes]}, path, null]},
            null,
        ]}
    };
    let number = |path: &str| doc! {"$cond": [{"$isNumber": path}, path, null]};
    let expected = doc! {
        "_id": 0,
        "seq": number("$seq"),
        "at": gate("$record.appended_at", 64),
        "kind": gate("$record.kind.type", 64),
        "turn": number("$record.kind.turn_sequence"),
        "origin": gate("$record.kind.origin_key", 256),
        "call": gate("$record.kind.call_id", 256),
        "status": gate("$record.kind.status", 64),
        "approval": gate("$record.kind.approval_id", 256),
    };
    assert_eq!(row, expected);
}

/// A stored row of exactly this size.
fn stored(bytes: usize) -> RawDocumentBuf {
    let empty = serialize_to_raw_document_buf(&doc! {"pad": ""}).unwrap();
    let pad = "p".repeat(bytes - empty.as_bytes().len());
    let row = serialize_to_raw_document_buf(&doc! {"pad": pad}).unwrap();
    assert_eq!(row.as_bytes().len(), bytes);
    row
}

#[test]
fn a_check_counts_every_row_that_it_reads() {
    let mut reading = unread();
    assert_eq!(reading.rest(), 0);
    let row = reading.take(stored(MIB)).unwrap();
    assert!(row.get_str("pad").is_ok());
    assert_eq!(reading.rest(), 0);
    for (rows, rounds) in [(&[MIB, 20][..], 1), (&[20, MIB, MIB], 2), (&[20], 0)] {
        for bytes in rows {
            reading.take(stored(*bytes)).unwrap();
        }
        assert_eq!(reading.rest(), rounds, "{rows:?}");
        // The next check starts from zero.
        assert_eq!(reading.rest(), 0);
    }
    // A row that cannot be decoded was read all the same.
    let mut broken = stored(2 * MIB).into_bytes();
    broken[4] = 0x7f;
    let broken = RawDocumentBuf::from_bytes(broken).unwrap();
    assert!(matches!(reading.take(broken), Err(ScanError::Invalid)));
    assert_eq!(reading.rest(), 1);
}

#[test]
fn a_check_rests_for_what_it_read_in_excess() {
    for (read, rounds) in [
        (0, 0),
        (1, 0),
        (8, 0),
        (9, 1),
        (16, 1),
        (17, 2),
        (24, 2),
        (25, 3),
    ] {
        assert_eq!(check_rest(read, 8), rounds, "{read}");
        assert_eq!(check_rest(read, 0), 0);
    }
}

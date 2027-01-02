//! The conditions that only the server can decide with its own time.

use super::sandbox_recovery_pause::selects;
use cma_core_store::agent_restart_dispatch::{live_lease_expression, live_restart_expression};
use cma_core_store::retained_provider_readback::revive_readback::executing_before_deadline;
use cma_core_store::sandbox_transactions::operation_phase::from_deadline_on;
use mongodb::bson::{doc, Document};

/// A row whose lease and deadline are read at this time of the server.
fn read_at(now: i64, lease: i64, deadline: i64) -> Document {
    doc! {
        "$NOW": now,
        "op_lease": {"lease_until_ms": lease, "deadline_at_ms": deadline},
    }
}

#[test]
fn a_time_condition_ends_at_its_exact_time() {
    let expression = |condition: Document| doc! {"$expr": condition};
    let lease = expression(live_lease_expression());
    let restart = expression(live_restart_expression());
    for (row, leased, restarts) in [
        (read_at(4, 5, 5), true, true),
        (read_at(5, 5, 9), false, false),
        (read_at(6, 5, 9), false, false),
        (read_at(5, 9, 5), true, false),
        (read_at(6, 9, 5), true, false),
        (doc! {"$NOW": 4_i64}, false, false),
        (
            doc! {"$NOW": 4_i64, "op_lease": {"lease_until_ms": 5_i64}},
            true,
            false,
        ),
    ] {
        assert_eq!(selects(&lease, &row), leased, "lease of {row}");
        assert_eq!(selects(&restart, &row), restarts, "restart of {row}");
    }
    for (now, before) in [(4, true), (5, false), (6, false)] {
        let row = read_at(now, 9, 5);
        assert_eq!(selects(&executing_before_deadline(), &row), before);
        assert_eq!(selects(&from_deadline_on(), &row), !before);
    }
    let unnamed = doc! {"$NOW": 4_i64, "op_lease": {"lease_until_ms": 5_i64}};
    assert!(!selects(&executing_before_deadline(), &unnamed));
}

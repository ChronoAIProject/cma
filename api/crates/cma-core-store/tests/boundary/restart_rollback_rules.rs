use cma_core_store::operation_rules::restart_rollback_rules::*;

#[test]
fn rollback_guard_preserves_inclusive_deadline() {
    let live = guard_fields(RollbackGuard::Live);
    assert_eq!(live.live, "$gt");
    assert_eq!(live.deadline_alternative, None);
    assert_eq!(live.cutoff, None);
    let cutoff = guard_fields(RollbackGuard::Deadline);
    assert_eq!(cutoff.deadline_alternative, Some("$gte"));
    assert_eq!(cutoff.cutoff, Some(("$lte", "$subtract", 4_000)));
    assert_eq!(cutoff.clock, "$$NOW");
}

#[test]
fn rollback_reservation_extends_only_initial_custody() {
    assert_eq!(
        reservation_update(true, 10, None),
        ReservationUpdate::ReadClock
    );
    for (initial, expiry, now, until) in [
        (true, 10, 100, 5_100),
        (true, 5_100, 100, 5_100),
        (true, 5_101, 100, 5_101),
        (true, 10, i64::MAX, i64::MAX),
        (false, 10, 100, 10),
    ] {
        assert_eq!(
            reservation_update(initial, expiry, Some(now)),
            ReservationUpdate::Write {
                phase: "fencing_rollback",
                until,
                extend: initial,
            }
        );
    }
}

#[test]
fn rollback_stops_under_higher_authority() {
    assert_eq!(stopped_row(u64::MAX, 13, "at"), None);
    assert_eq!(
        stopped_row(7, 13, "at"),
        Some(StoppedRow {
            status: "stopped",
            reason: "owner",
            requested: None,
            stopped_at: "at",
            updated_at: "at",
            authority: 13,
            revision: 8,
            clear_debt: true,
            unset: [
                "control_restart_active_v1",
                "control_restart_dispatch_v1",
                "agent_restart_dispatch",
                "restart_rollback_reservation",
                "control_restart_stream_v1",
                "control_restart_relay_predecessor"
            ],
        })
    );
}

#[test]
fn rollback_refuses_missing_reservation_before_corrupt_acceptance() {
    assert_eq!(
        rollback_check(false, Some(Err(true)), None, None),
        RollbackCheck::Conflict
    );
    assert_eq!(
        rollback_check(true, None, None, None),
        RollbackCheck::ReadAcceptance
    );
    assert_eq!(
        rollback_check(true, Some(Err(true)), None, None),
        RollbackCheck::Corrupt
    );
    assert_eq!(
        rollback_check(true, Some(Err(false)), None, None),
        RollbackCheck::Conflict
    );
    assert_eq!(
        rollback_check(true, Some(Ok(())), None, None),
        RollbackCheck::CheckSource
    );
    assert_eq!(
        rollback_check(true, Some(Ok(())), Some(false), None),
        RollbackCheck::Conflict
    );
    assert_eq!(
        rollback_check(true, Some(Ok(())), Some(true), None),
        RollbackCheck::CheckStop
    );
    assert_eq!(
        rollback_check(true, Some(Ok(())), Some(true), Some(false)),
        RollbackCheck::Conflict
    );
    assert_eq!(
        rollback_check(true, Some(Ok(())), Some(true), Some(true)),
        RollbackCheck::Confirmed
    );
}

#[test]
fn rollback_readback_requires_both_witnesses() {
    assert_eq!(
        rollback_read("agent", 13, &1, &2, None),
        RollbackRead::Read {
            agent: "agent",
            fence: 13,
            status: "stopped",
            operation: &1,
            finality: &2,
        }
    );
    assert_eq!(
        rollback_read("agent", 13, &1, &2, Some(false)),
        RollbackRead::Unconfirmed
    );
    assert_eq!(
        rollback_read("agent", 13, &1, &2, Some(true)),
        RollbackRead::Applied
    );
}

#[test]
fn rollback_reservation_returns_the_stored_lease() {
    let same = |stored: &u8, expected: &u8| stored == expected;
    let unneeded = |_: &u8, _: &u8| panic!("reservation has no comparable row");
    assert_eq!(
        reservation_read("agent", 12, "op", &1, None, unneeded, None::<&u8>),
        ReservationRead::Read {
            agent: "agent",
            fence: 12,
            operation: "op",
            phase: "fencing_rollback",
            reservation: &1,
        }
    );
    assert_eq!(
        reservation_read("agent", 12, "op", &1, Some(None), unneeded, Some(&2)),
        ReservationRead::Unconfirmed
    );
    assert_eq!(
        reservation_read("agent", 12, "op", &1, Some(Some(&3)), same, Some(&2)),
        ReservationRead::Unconfirmed
    );
    assert_eq!(
        reservation_read("agent", 12, "op", &1, Some(Some(&1)), same, None::<&u8>),
        ReservationRead::DecodeLease
    );
    assert_eq!(
        reservation_read("agent", 12, "op", &1, Some(Some(&1)), same, Some(&2)),
        ReservationRead::Applied(&2)
    );
}

#[test]
fn rollback_evidence_requires_higher_authority_and_no_processes() {
    let runtime = RollbackRuntime {
        sandbox: "sandbox",
        generation: 3,
        boot: "boot",
        home: "home",
    };
    let expected = RollbackIdentity {
        operation: "op",
        effect: "stop",
        agent: "agent",
        workspace: "workspace",
        original: 4,
        writer: 7,
        signed_writer: 7,
        signed_authority: 8,
        runtime,
        worktree: 5,
        conversation: "conversation",
    };
    let good = RollbackEvidence {
        active_operation: "op",
        reserved_operation: Some("op"),
        reserved_effect: Some("stop"),
        reserved_writer: Some(7),
        reserved_authority: Some(8),
        authority: 8,
        live: 0,
        slot: "agent",
        effect: "stop",
        original: 4,
        workspace: Some("workspace"),
        runtime,
        retained_runtime: true,
        worktree: 5,
        conversation: Some("conversation"),
    };
    assert!(rollback_evidence(expected, good));
    assert!(!rollback_evidence(
        expected,
        RollbackEvidence {
            authority: 7,
            ..good
        }
    ));
    assert!(!rollback_evidence(
        expected,
        RollbackEvidence { live: 1, ..good }
    ));
    assert!(!rollback_evidence(
        expected,
        RollbackEvidence {
            reserved_effect: None,
            ..good
        }
    ));
    assert!(!rollback_evidence(
        expected,
        RollbackEvidence {
            retained_runtime: false,
            ..good
        }
    ));
}

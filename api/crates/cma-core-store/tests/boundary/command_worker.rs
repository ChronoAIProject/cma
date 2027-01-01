use cma_core_store::agent_commands::{
    command_worker::{
        page::read_scanned,
        rules::{
            next_worker_step, observed_lifetime, readback_source, scan_is_full, scanned_row,
            worker_session, ChangeKind, JoinedLease, NextWorkerStep, ReadbackSource, RowRead,
            ScannedRow, WorkerEnd, WorkerSession,
        },
    },
    records,
};
use layer2_core::sandbox::agent_io::{AgentCommand, CommandLedgerError};
use mongodb::bson::doc;

use crate::queued_interrupt::command;

const BOTH: [bool; 2] = [false, true];

#[test]
fn a_lease_change_needs_no_permit() {
    for kind in [ChangeKind::Claim, ChangeKind::Renew, ChangeKind::Release] {
        assert_eq!(worker_session(kind, true), WorkerSession::WithoutPermit);
        assert_eq!(worker_session(kind, false), WorkerSession::Admitted);
    }
    for kind in [ChangeKind::Reconcile, ChangeKind::Reject] {
        for has_member in BOTH {
            assert_eq!(worker_session(kind, has_member), WorkerSession::Admitted);
        }
    }
}

#[test]
fn an_unknown_change_is_answered_only_when_stored() {
    let refused = |conflict, reconciling| {
        next_worker_step(WorkerEnd::Refused {
            conflict,
            reconciling,
        })
    };
    assert_eq!(refused(true, true), NextWorkerStep::AfterYield);
    assert_eq!(refused(true, false), NextWorkerStep::Refuse);
    assert_eq!(refused(false, true), NextWorkerStep::Refuse);
    assert_eq!(refused(false, false), NextWorkerStep::Refuse);
    for (end, next) in [
        (
            WorkerEnd::Driver { transient: true },
            NextWorkerStep::AfterYield,
        ),
        (
            WorkerEnd::Driver { transient: false },
            NextWorkerStep::Unavailable,
        ),
        (WorkerEnd::CommitAborted, NextWorkerStep::AtOnce),
        (WorkerEnd::CommitFailed, NextWorkerStep::Unavailable),
        (
            WorkerEnd::CommitUnknown { stored: true },
            NextWorkerStep::Answer,
        ),
        (
            WorkerEnd::CommitUnknown { stored: false },
            NextWorkerStep::Unavailable,
        ),
    ] {
        assert_eq!(next_worker_step(end), next, "{end:?}");
    }
}

#[test]
fn a_block_is_confirmed_by_its_own_row() {
    assert_eq!(readback_source(true, true), ReadbackSource::Block);
    assert_eq!(readback_source(false, true), ReadbackSource::Receipt);
    assert_eq!(readback_source(true, false), ReadbackSource::Receipt);
    assert_eq!(readback_source(false, false), ReadbackSource::Receipt);
}

#[test]
fn a_scan_ends_at_its_limit() {
    assert!(!scan_is_full(0, 1));
    assert!(scan_is_full(1, 1));
    assert!(!scan_is_full(49, 50));
    assert!(scan_is_full(50, 50));
}

#[test]
fn a_loss_without_a_receipt_is_recorded() {
    assert_eq!(scanned_row(RowRead::Command, None), ScannedRow::Return);
    assert_eq!(
        scanned_row(RowRead::Command, Some(true)),
        ScannedRow::Return
    );
    assert_eq!(
        scanned_row(RowRead::Command, Some(false)),
        ScannedRow::Record
    );
    for receipt in [None, Some(false), Some(true)] {
        assert_eq!(scanned_row(RowRead::Damaged, receipt), ScannedRow::Record);
        assert_eq!(scanned_row(RowRead::Refused, receipt), ScannedRow::Refuse);
    }
}

#[test]
fn a_scan_returns_readable_rows_only() {
    let stored = command(AgentCommand::message("work"))
        .record(1, 5, None)
        .unwrap();
    let row = records::document(&stored).unwrap();
    assert_eq!(read_scanned(&row), Ok(Some(stored)));

    let mut damaged = row.clone();
    damaged.insert("revision", "one");
    assert_eq!(read_scanned(&damaged), Ok(None));
    assert_eq!(records::read(&damaged), Err(CommandLedgerError::Corrupt));
    assert_eq!(read_scanned(&doc! {"_id": "command"}), Ok(None));
}

#[test]
fn an_ended_lease_names_no_owner() {
    let lease = |agent, expires_at| Some(JoinedLease { agent, expires_at });
    let own = |expires_at, now| observed_lifetime(1, lease("agent", expires_at), "agent", now);
    assert_eq!(own(1_500, 1_000), Some(500));
    assert_eq!(own(1_001, 1_000), Some(1));
    assert_eq!(own(1_000, 1_000), None);
    assert_eq!(own(999, 1_000), None);
    assert_eq!(own(i64::MAX, -1), None);
    assert_eq!(own(i64::MAX, 0), Some(i64::MAX.unsigned_abs()));
    assert_eq!(own(i64::MIN, 1_000), None);
    // Another Agent, no joined row and more than one of them name no owner.
    let other = lease("other", 1_500);
    assert_eq!(observed_lifetime(1, other, "agent", 1_000), None);
    for joined in [0, 1, 2] {
        assert_eq!(observed_lifetime(joined, None, "agent", 1_000), None);
        assert_eq!(
            observed_lifetime(joined, lease("agent", 1_500), "agent", 1_000).is_some(),
            joined == 1
        );
    }
}

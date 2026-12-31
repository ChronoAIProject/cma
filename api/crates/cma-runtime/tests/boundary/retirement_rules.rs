use cma_runtime::retirement_rules::*;

#[test]
fn archive_transfer_contract() {
    assert!(transfer_version_allowed(Version::Legacy));
    assert!(transfer_version_allowed(Version::Indexed));
    assert!(!transfer_version_allowed(Version::Collection));
    assert!(!transfer_version_allowed(Version::Bounded));
    let digest = &[b'a'; 64];
    assert!(valid_transfer_proof(digest, digest, digest, 65_536));
    for records in [0, 65_537] {
        assert!(!valid_transfer_proof(digest, digest, digest, records));
    }
    assert!(!valid_transfer_proof(digest, &[b'A'; 64], digest, 1));
    assert!(!valid_transfer_proof(digest, digest, &[b'g'; 64], 1));

    use TransferStep::{VisitSources, WriteCompletion};
    assert_eq!(
        transfer_steps(Direction::Deactivate),
        [
            Some(WriteCompletion(false)),
            Some(VisitSources),
            Some(WriteCompletion(true))
        ]
    );
    assert_eq!(
        transfer_steps(Direction::RestoreHeld),
        [Some(WriteCompletion(false)), Some(VisitSources), None]
    );
    assert!(single_write(1));
    assert!(!single_write(0));
    assert!(!single_write(2));
}

#[test]
fn inventory_scope_contract() {
    assert_eq!(
        scope_column(InventoryTable::Operations),
        Some(ScopeColumn::Pending)
    );
    assert_eq!(
        scope_column(InventoryTable::Processes),
        Some(ScopeColumn::Processes)
    );
    for table in [
        InventoryTable::Authority,
        InventoryTable::Cleanup,
        InventoryTable::Scopes,
    ] {
        assert_eq!(scope_column(table), None);
    }
    assert_eq!(operation_counts(1, true), (0, 1, 1));
    assert_eq!(operation_counts(1, false), (0, 1, 0));
    assert_eq!(operation_counts(2, true), (1, 0, 0));

    assert!(!scope_changed(None, &[8]));
    assert!(!scope_changed(Some(&[8]), &[8]));
    assert!(scope_changed(Some(&[8]), &[8, 0]));
    assert!(scope_total_matches(None, 0));
    assert!(!scope_total_matches(None, 1));
    assert!(scope_total_matches(Some(2), 2));
    assert!(!scope_total_matches(Some(2), 3));
    assert_eq!(add_units(i64::MAX - 1, 1), Some(i64::MAX));
    assert_eq!(add_units(i64::MAX, 1), None);
    assert_eq!(add_units(8, -1), None);

    use AccountingStep::*;
    assert_eq!(
        accounting_steps(AccountingRow::Operation {
            scope: b"tenant",
            status: 1,
            normal: false
        }),
        [
            Some(Operation),
            Some(Terminal(0)),
            Some(Reserve(1)),
            Some(Pending(0)),
            Some(Scope {
                key: b"tenant",
                value: 0,
                table: InventoryTable::Operations
            })
        ],
    );
    assert_eq!(
        accounting_steps(AccountingRow::Scope {
            pending: 3,
            processes: 4
        }),
        [
            Some(ReportPending(3)),
            Some(ReportProcesses(4)),
            None,
            None,
            None
        ],
    );

    let totals = [3, 8, 4, 7];
    let context = [29, 14_155_776, 8, 4, 7];
    assert!(accounting_matches(totals, context, [1, 2], [1, 2], false));
    assert!(!accounting_matches(totals, context, [1, 2], [2, 1], false));
    assert!(!accounting_matches(totals, context, [1, 2], [1, 2], true));
    assert!(!accounting_matches(
        [i64::MAX, 8, 4, 7],
        context,
        [1, 2],
        [1, 2],
        false
    ));
}

#[test]
fn historical_sample_contract() {
    assert_eq!(
        historical_reservation(false, false, Some(true)),
        ReservationPlan {
            steps: [
                Some(ReservationStep::Cleanup(CleanupChange::Consume)),
                Some(ReservationStep::Record(CleanupChange::Consume)),
                None,
            ],
            pending: false
        }
    );
    assert_eq!(
        historical_reservation(false, true, None),
        ReservationPlan {
            steps: [
                Some(ReservationStep::Cleanup(CleanupChange::Insert(true))),
                Some(ReservationStep::Record(CleanupChange::Insert(true))),
                Some(ReservationStep::IncrementPending),
            ],
            pending: true
        }
    );
    assert_eq!(
        historical_reservation(true, false, Some(true)),
        ReservationPlan {
            steps: [
                Some(ReservationStep::Cleanup(CleanupChange::InsertParent)),
                Some(ReservationStep::Record(CleanupChange::InsertParent)),
                None,
            ],
            pending: false
        }
    );
    assert_eq!(historical_reservation_bytes(CleanupChange::Consume, 0), 0);
    assert_eq!(
        historical_reservation_bytes(CleanupChange::InsertParent, 0),
        4_718_592
    );
    assert_eq!(
        historical_reservation_bytes(CleanupChange::InsertParent, 1),
        9_437_184
    );

    use HistoricalFinish::{RecordTerminal, ReleasePending, RemoveEmptyScope};
    assert_eq!(
        historical_finish_steps(true),
        [
            Some(RecordTerminal),
            Some(ReleasePending),
            Some(RemoveEmptyScope)
        ]
    );
    assert_eq!(
        historical_finish_steps(false),
        [Some(RecordTerminal), None, Some(RemoveEmptyScope)]
    );
}

//! Decisions for held archive transfers and historical inventory accounting.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_rules_spec.rs");

use crate::enforcement::{exact_bytes, lower_hex};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Legacy = 1,
    Indexed = 2,
    Collection = 3,
    Bounded = 4,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Deactivate,
    RestoreHeld,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures transfer_version_rule(version, allowed)
))]
pub fn transfer_version_allowed(version: Version) -> bool {
    matches!(version, Version::Legacy | Version::Indexed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures transfer_proof_rule(group_key@, source@, observation@, records, allowed)
))]
pub fn valid_transfer_proof(
    group_key: &[u8],
    source: &[u8],
    observation: &[u8],
    records: u32,
) -> bool {
    lower_hex(group_key, 64)
        && lower_hex(source, 64)
        && lower_hex(observation, 64)
        && records > 0
        && records <= 65_536
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferStep {
    WriteCompletion(bool),
    VisitSources,
}

#[cfg_attr(verus_keep_ghost, verus_spec(steps =>
    ensures transfer_step_rule(direction, steps)
))]
pub fn transfer_steps(direction: Direction) -> [Option<TransferStep>; 3] {
    [
        Some(TransferStep::WriteCompletion(false)),
        Some(TransferStep::VisitSources),
        match direction {
            Direction::Deactivate => Some(TransferStep::WriteCompletion(true)),
            Direction::RestoreHeld => None,
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures single_write_rule(changed, accepted)))]
pub fn single_write(changed: usize) -> bool {
    changed == 1
}

// Historical snapshots reserve four 1 MiB + 64 KiB outcomes and 64 4 KiB pages.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HISTORICAL_OUTCOME_BYTES: i64 = 4_718_592;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventoryTable {
    Operations,
    Authority,
    Cleanup,
    Scopes,
    Processes,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeColumn {
    Pending,
    Processes,
}

#[cfg_attr(verus_keep_ghost, verus_spec(column => ensures scope_column_rule(table, column)))]
pub fn scope_column(table: InventoryTable) -> Option<ScopeColumn> {
    match table {
        InventoryTable::Operations => Some(ScopeColumn::Pending),
        InventoryTable::Processes => Some(ScopeColumn::Processes),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures operation_counts_rule(status, normal, out)))]
pub fn operation_counts(status: i64, normal: bool) -> (i64, i64, i64) {
    let pending = if status < 2 { 1 } else { 0 };
    (1 - pending, pending, if normal { pending } else { 0 })
}

#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures scope_change_rule(current, next@, changed)))]
pub fn scope_changed(current: Option<&[u8]>, next: &[u8]) -> bool {
    match current {
        Some(current) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                crate::held_import_rules::complete_byte_equality(current@, next@);
            }
            !exact_bytes(current, next)
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures scope_total_rule(reported, observed, matches)))]
pub fn scope_total_matches(reported: Option<i64>, observed: i64) -> bool {
    reported.unwrap_or(0) == observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(sum => ensures add_units_rule(total, value, sum)))]
pub fn add_units(total: i64, value: i64) -> Option<i64> {
    if value < 0 || total > i64::MAX - value {
        None
    } else {
        Some(total + value)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures accounting_rule(totals, context, reported, observed, scope_pending, matches)
))]
pub fn accounting_matches(
    totals: [i64; 4],
    context: [i64; 5],
    reported: [i64; 2],
    observed: [i64; 2],
    scope_pending: bool,
) -> bool {
    let [reservations, operations, authority, terminal] = totals;
    let Some(reserved) = reservations.checked_mul(HISTORICAL_OUTCOME_BYTES) else {
        return false;
    };
    !scope_pending
        && context[1] == reserved
        && context[2] == operations
        && context[3] == authority
        && context[4] == terminal
        && reported[0] == observed[0]
        && reported[1] == observed[1]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupChange {
    Insert(bool),
    Consume,
    Keep,
    InsertParent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationStep {
    Cleanup(CleanupChange),
    Record(CleanupChange),
    IncrementPending,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReservationPlan {
    pub steps: [Option<ReservationStep>; 3],
    pub pending: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures historical_reservation_rule(skill, present, existing, plan)
))]
pub fn historical_reservation(
    skill: bool,
    present: bool,
    existing: Option<bool>,
) -> ReservationPlan {
    let covered = !present && existing == Some(true);
    let cleanup = if skill {
        CleanupChange::InsertParent
    } else if existing.is_none() {
        CleanupChange::Insert(present)
    } else if covered {
        CleanupChange::Consume
    } else {
        CleanupChange::Keep
    };
    ReservationPlan {
        steps: [
            Some(ReservationStep::Cleanup(cleanup)),
            Some(ReservationStep::Record(cleanup)),
            if covered {
                None
            } else {
                Some(ReservationStep::IncrementPending)
            },
        ],
        pending: !covered,
    }
}

// The parent cleanup insert has one VALUES row and ignores a key conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(bytes =>
    requires inserted <= 1
    ensures historical_bytes_rule(change, inserted, bytes)
))]
pub fn historical_reservation_bytes(change: CleanupChange, inserted: usize) -> i64 {
    match change {
        CleanupChange::Consume => 0,
        CleanupChange::Insert(true) => 2 * HISTORICAL_OUTCOME_BYTES,
        CleanupChange::InsertParent if inserted != 0 => 2 * HISTORICAL_OUTCOME_BYTES,
        _ => HISTORICAL_OUTCOME_BYTES,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoricalFinish {
    RecordTerminal,
    ReleasePending,
    RemoveEmptyScope,
}

#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures historical_finish_rule(normal, steps)))]
pub fn historical_finish_steps(normal: bool) -> [Option<HistoricalFinish>; 3] {
    [
        Some(HistoricalFinish::RecordTerminal),
        if normal {
            Some(HistoricalFinish::ReleasePending)
        } else {
            None
        },
        Some(HistoricalFinish::RemoveEmptyScope),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AccountingRow<'a> {
    Operation {
        scope: &'a [u8],
        status: i64,
        normal: bool,
    },
    Authority,
    Cleanup {
        available: bool,
    },
    Scope {
        pending: i64,
        processes: i64,
    },
    Process {
        scope: &'a [u8],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountingStep<'a> {
    Operation,
    Authority,
    Terminal(i64),
    Reserve(i64),
    Pending(i64),
    Process,
    ReportPending(i64),
    ReportProcesses(i64),
    Scope {
        key: &'a [u8],
        value: i64,
        table: InventoryTable,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures accounting_row_rule(row, steps)))]
pub fn accounting_steps(row: AccountingRow<'_>) -> [Option<AccountingStep<'_>>; 5] {
    use AccountingStep::*;
    match row {
        AccountingRow::Operation {
            scope,
            status,
            normal,
        } => {
            let (terminal, pending, normal_pending) = operation_counts(status, normal);
            [
                Some(Operation),
                Some(Terminal(terminal)),
                Some(Reserve(pending)),
                Some(Pending(normal_pending)),
                Some(Scope {
                    key: scope,
                    value: normal_pending,
                    table: InventoryTable::Operations,
                }),
            ]
        }
        AccountingRow::Authority => [Some(Authority), None, None, None, None],
        AccountingRow::Cleanup { available } => [
            Some(Reserve(if available { 1 } else { 0 })),
            None,
            None,
            None,
            None,
        ],
        AccountingRow::Scope { pending, processes } => [
            Some(ReportPending(pending)),
            Some(ReportProcesses(processes)),
            None,
            None,
            None,
        ],
        AccountingRow::Process { scope } => [
            Some(Process),
            Some(Scope {
                key: scope,
                value: 1,
                table: InventoryTable::Processes,
            }),
            None,
            None,
            None,
        ],
    }
}

verus! {
    use crate::enforcement::{lowercase_hex, same_bytes};

    pub open spec fn transfer_version_rule(version: Version, allowed: bool) -> bool {
        allowed <==> (version is Legacy || version is Indexed)
    }

    pub open spec fn transfer_proof_rule(
        group_key: Seq<u8>, source: Seq<u8>, observation: Seq<u8>, records: u32, allowed: bool,
    ) -> bool {
        allowed <==> 1 <= records <= 65_536
            && lowercase_hex(group_key, 64)
            && lowercase_hex(source, 64)
            && lowercase_hex(observation, 64)
    }

    pub open spec fn transfer_step_rule(direction: Direction, steps: [Option<TransferStep>; 3]) -> bool {
        let hold = Some(TransferStep::WriteCompletion(false));
        let visit = Some(TransferStep::VisitSources);
        let complete = Some(TransferStep::WriteCompletion(true));
        steps@ == match direction {
            Direction::Deactivate => seq![hold, visit, complete],
            Direction::RestoreHeld => seq![hold, visit, None],
        }
    }

    pub open spec fn single_write_rule(changed: usize, accepted: bool) -> bool {
        accepted <==> changed == 1
    }

    pub open spec fn scope_column_rule(table: InventoryTable, column: Option<ScopeColumn>) -> bool {
        &&& (column == Some(ScopeColumn::Pending) <==> table is Operations)
        &&& (column == Some(ScopeColumn::Processes) <==> table is Processes)
        &&& (column is None <==> !(table is Operations || table is Processes))
    }

    pub open spec fn operation_counts_rule(
        status: i64, normal: bool, counts: (i64, i64, i64),
    ) -> bool {
        &&& counts.0 + counts.1 == 1
        &&& counts.0 == if status >= 2 { 1i64 } else { 0i64 }
        &&& counts.2 == if normal { counts.1 } else { 0i64 }
    }

    pub open spec fn scope_change_rule(current: Option<&[u8]>, next: Seq<u8>, changed: bool) -> bool {
        changed <==> current is Some && !same_bytes(current.unwrap()@, next)
    }

    pub open spec fn scope_total_rule(reported: Option<i64>, observed: i64, matches: bool) -> bool {
        matches <==> (reported == Some(observed) || (reported is None && observed == 0))
    }

    pub open spec fn add_units_rule(total: i64, value: i64, sum: Option<i64>) -> bool {
        let exact = total as int + value as int;
        &&& (sum is Some <==> value >= 0 && exact <= i64::MAX)
        &&& (sum is Some ==> sum.unwrap() as int == exact)
    }

    pub open spec fn accounting_rule(
        totals: [i64; 4], context: [i64; 5], reported: [i64; 2], observed: [i64; 2],
        scope_pending: bool, matches: bool,
    ) -> bool {
        matches <==> !scope_pending
            && context@[2] == totals@[1]
            && context@[3] == totals@[2]
            && context@[4] == totals@[3]
            && context@[1] as int == totals@[0] as int * HISTORICAL_OUTCOME_BYTES as int
            && reported@[0] == observed@[0]
            && reported@[1] == observed@[1]
    }

    pub open spec fn historical_reservation_rule(
        skill: bool, present: bool, existing: Option<bool>, plan: ReservationPlan,
    ) -> bool {
        let writes = plan.steps@;
        let change = match writes[0] {
            Some(ReservationStep::Cleanup(value)) => value,
            _ => CleanupChange::Keep,
        };
        &&& (plan.pending <==> present || existing != Some(true))
        &&& writes == seq![
            Some(ReservationStep::Cleanup(change)), Some(ReservationStep::Record(change)),
            if plan.pending { Some(ReservationStep::IncrementPending) } else { None },
        ]
        &&& (change == CleanupChange::InsertParent <==> skill)
        &&& (change == CleanupChange::Insert(present) <==> !skill && existing is None)
        &&& (change == CleanupChange::Consume <==> !skill && !plan.pending)
        &&& (change == CleanupChange::Keep <==> !skill && plan.pending && existing is Some)
    }

    pub open spec fn historical_bytes_rule(change: CleanupChange, inserted: usize, bytes: i64) -> bool {
        let extra = match change {
            CleanupChange::Consume => -1int,
            CleanupChange::Insert(true) => 1int,
            CleanupChange::InsertParent => inserted as int,
            _ => 0int,
        };
        bytes as int == HISTORICAL_OUTCOME_BYTES as int * (1 + extra)
    }

    pub open spec fn historical_finish_rule(normal: bool, steps: [Option<HistoricalFinish>; 3]) -> bool {
        let record = Some(HistoricalFinish::RecordTerminal);
        let pending = Some(HistoricalFinish::ReleasePending);
        let prune = Some(HistoricalFinish::RemoveEmptyScope);
        steps@ == if normal { seq![record, pending, prune] } else { seq![record, None, prune] }
    }
    pub open spec fn accounting_row_rule(
        row: AccountingRow<'_>, steps: [Option<AccountingStep<'_>>; 5],
    ) -> bool {
        use AccountingStep::*;
        steps@ == match row {
            AccountingRow::Operation { scope, status, normal } => {
                let terminal = status >= 2;
                let ordinary = if !terminal && normal { 1 } else { 0 };
                seq![
                    Some(Operation), Some(Terminal(if terminal { 1 } else { 0 })),
                    Some(Reserve(if terminal { 0 } else { 1 })), Some(Pending(ordinary)),
                    Some(Scope { key: scope, value: ordinary, table: InventoryTable::Operations }),
                ]
            },
            AccountingRow::Authority => seq![Some(Authority), None, None, None, None],
            AccountingRow::Cleanup { available } => seq![
                Some(Reserve(if available { 1 } else { 0 })), None, None, None, None,
            ],
            AccountingRow::Scope { pending, processes } => seq![
                Some(ReportPending(pending)), Some(ReportProcesses(processes)), None, None, None,
            ],
            AccountingRow::Process { scope } => seq![
                Some(Process), Some(Scope { key: scope, value: 1, table: InventoryTable::Processes }),
                None, None, None,
            ],
        }
    }
}

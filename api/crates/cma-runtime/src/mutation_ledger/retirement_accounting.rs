//! Reconcile the complete inventory without retaining its rows in memory.
//! This proves internal accounting only, never retirement eligibility.
use cma_runtime::retirement_rules::{
    accounting_matches, accounting_steps, add_units, scope_changed, scope_column,
    scope_total_matches, AccountingRow, AccountingStep, InventoryTable, ScopeColumn,
};
use rusqlite::{Connection, OptionalExtension};

use super::{Auxiliary, Context, Kind, SourceRow};
use crate::failure::Result;
use crate::mutation_ledger::{invalid, storage_error};

pub(super) use cma_runtime::retirement_rules::HISTORICAL_OUTCOME_BYTES;

#[derive(Clone, Default)]
pub(super) struct Audit {
    operations: i64,
    authority: i64,
    terminal: i64,
    reservations: i64,
    normal_pending: i64,
    processes: i64,
    reported_pending: i64,
    reported_processes: i64,
    scope: Option<ScopeCount>,
}

#[derive(Clone)]
struct ScopeCount {
    key: Vec<u8>,
    value: i64,
}

impl Audit {
    // formal: core — Project SourceRow and apply accounting_steps in order, including SQLite scope reconciliation. | retirement_rules::accounting_steps
    pub(super) fn observe(&mut self, db: &Connection, row: &SourceRow) -> Result<()> {
        let row = match row {
            SourceRow::Operation {
                scope,
                status,
                normal,
                ..
            } => AccountingRow::Operation {
                scope,
                status: *status,
                normal: *normal,
            },
            SourceRow::Authority { .. } => AccountingRow::Authority,
            SourceRow::Auxiliary(Auxiliary::Cleanup { available, .. }) => AccountingRow::Cleanup {
                available: *available,
            },
            SourceRow::Auxiliary(Auxiliary::Scope {
                pending, processes, ..
            }) => AccountingRow::Scope {
                pending: *pending,
                processes: *processes,
            },
            SourceRow::Auxiliary(Auxiliary::Process { scope, .. }) => {
                AccountingRow::Process { scope }
            }
        };
        for step in accounting_steps(row).into_iter().flatten() {
            match step {
                AccountingStep::Operation => add(&mut self.operations, 1)?,
                AccountingStep::Authority => add(&mut self.authority, 1)?,
                AccountingStep::Terminal(value) => add(&mut self.terminal, value)?,
                AccountingStep::Reserve(value) => add(&mut self.reservations, value)?,
                AccountingStep::Pending(value) => add(&mut self.normal_pending, value)?,
                AccountingStep::Process => add(&mut self.processes, 1)?,
                AccountingStep::ReportPending(value) => add(&mut self.reported_pending, value)?,
                AccountingStep::ReportProcesses(value) => add(&mut self.reported_processes, value)?,
                AccountingStep::Scope { key, value, table } => self.scope(db, key, value, table)?,
            }
        }
        Ok(())
    }

    // formal: core — Flush the previous scope through SQLite only when scope_changed selects it, then apply add_units. | retirement_rules::scope_changed
    fn scope(
        &mut self,
        db: &Connection,
        key: &[u8],
        value: i64,
        table: InventoryTable,
    ) -> Result<()> {
        if scope_changed(self.scope.as_ref().map(|scope| scope.key.as_slice()), key) {
            self.flush(db, table)?;
        }
        let scope = self.scope.get_or_insert_with(|| ScopeCount {
            key: key.into(),
            value: 0,
        });
        add(&mut scope.value, value)
    }

    // Each source table is in primary-key scope order. One point read when a
    // scope ends proves its exact total; pages carry only the current subtotal.
    // Global totals also detect nonzero scope rows with no matching sources.
    // formal: core — Reconcile the selected SQLite column with scope_total_matches. | retirement_rules::scope_total_matches
    fn flush(&mut self, db: &Connection, table: InventoryTable) -> Result<()> {
        let Some(scope) = self.scope.take() else {
            return Ok(());
        };
        let query = match scope_column(table).ok_or_else(invalid)? {
            ScopeColumn::Pending => "SELECT pending FROM scope_budget WHERE scope=?",
            ScopeColumn::Processes => "SELECT processes FROM scope_budget WHERE scope=?",
        };
        let reported: Option<i64> = db
            .query_row(query, [scope.key], |r| r.get(0))
            .optional()
            .map_err(|_| storage_error())?;
        if !scope_total_matches(reported, scope.value) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: core — A present column from scope_column requires the final SQLite subtotal read. | retirement_rules::scope_column
    pub(super) fn end_table(&mut self, db: &Connection, kind: Kind) -> Result<()> {
        let table = match kind {
            Kind::Operations => InventoryTable::Operations,
            Kind::Authority => InventoryTable::Authority,
            Kind::Cleanup => InventoryTable::Cleanup,
            Kind::Scopes => InventoryTable::Scopes,
            Kind::Processes => InventoryTable::Processes,
        };
        if scope_column(table).is_some() {
            self.flush(db, table)?;
        }
        Ok(())
    }

    // formal: core — Project the SQLite-backed Context accounting and the audit fields into accounting_matches. | retirement_rules::accounting_matches
    pub(super) fn finish(&self, context: &Context) -> Result<()> {
        if !accounting_matches(
            [
                self.reservations,
                self.operations,
                self.authority,
                self.terminal,
            ],
            context.accounting,
            [self.reported_pending, self.reported_processes],
            [self.normal_pending, self.processes],
            self.scope.is_some(),
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

// formal: core — Map the checked add_units result to the supervisor RuntimeError. | retirement_rules::add_units
fn add(total: &mut i64, value: i64) -> Result<()> {
    *total = add_units(*total, value).ok_or_else(invalid)?;
    Ok(())
}

/// Reproduce the historical accounting only in explicitly created probe stores.
pub(in crate::mutation_ledger) mod historical_sample {
    use cma_runtime::retirement_rules::{
        historical_finish_steps, historical_reservation, historical_reservation_bytes,
        single_write, CleanupChange, HistoricalFinish, ReservationStep,
    };
    use rusqlite::{params, Connection, OptionalExtension};

    use super::{invalid, storage_error, Result, HISTORICAL_OUTCOME_BYTES as OUTCOME};
    use crate::mutation_authority::{Disposition, ResourceKey};
    use crate::mutation_journal::Operation;
    use crate::mutation_ledger::authority;

    // formal: core — Apply historical_reservation against the SQLite cleanup and scope rows in order. | retirement_rules::historical_reservation
    pub(in crate::mutation_ledger) fn reserve(
        db: &Connection,
        scope: &[u8; 8],
        operation: &Operation,
    ) -> Result<bool> {
        let (resource, disposition) = crate::mutation_authority::resource_operation(operation);
        let key = authority::key(&resource)?;
        let existing: Option<bool> = db
            .query_row(
                "SELECT available FROM cleanup_budget WHERE scope=? AND resource=?",
                params![scope.as_slice(), key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| storage_error())?;
        let mut skill_agent = if let ResourceKey::AgentSkill { agent_id, .. } = resource {
            Some(agent_id)
        } else {
            None
        };
        let plan = historical_reservation(
            skill_agent.is_some(),
            disposition == Disposition::Present,
            existing,
        );
        let mut inserted_parent = 0;
        for step in plan.steps.into_iter().flatten() {
            match step {
                ReservationStep::Cleanup(CleanupChange::Insert(available)) => {
                    db.execute(
                        "INSERT INTO cleanup_budget VALUES (?,?,?)",
                        params![scope.as_slice(), key, available],
                    )
                    .map_err(|_| storage_error())?;
                }
                ReservationStep::Cleanup(CleanupChange::Consume) => {
                    db.execute(
                        "UPDATE cleanup_budget SET available=0 WHERE scope=? AND resource=?",
                        params![scope.as_slice(), key],
                    )
                    .map_err(|_| storage_error())?;
                }
                ReservationStep::Cleanup(CleanupChange::Keep) => {}
                ReservationStep::Cleanup(CleanupChange::InsertParent) => {
                    // A skill may predate the home journal. Reserve its parent's removal too.
                    let agent_id = skill_agent
                        .take()
                        .expect("the parent plan belongs to an Agent skill");
                    let parent = authority::key(&ResourceKey::AgentHome { agent_id })?;
                    inserted_parent = db.execute(
                        "INSERT INTO cleanup_budget VALUES (zeroblob(8),?,1) ON CONFLICT DO NOTHING",
                        [parent],
                    )
                    .map_err(|_| storage_error())?;
                }
                ReservationStep::Record(change) => {
                    // One VALUES row either inserts once or conflicts.
                    if inserted_parent > 1 {
                        return Err(invalid());
                    }
                    let reserved = historical_reservation_bytes(change, inserted_parent);
                    db.execute(
                        "UPDATE accounting SET reserved=reserved+?,operations=operations+1 WHERE singleton=1",
                        [reserved],
                    )
                    .map_err(|_| storage_error())?;
                }
                ReservationStep::IncrementPending => {
                    db.execute(
                        "INSERT INTO scope_budget VALUES (?,1,0) ON CONFLICT(scope) DO UPDATE SET pending=pending+1",
                        [scope.as_slice()],
                    )
                    .map_err(|_| storage_error())?;
                }
            }
        }
        Ok(plan.pending)
    }

    // formal: core — Execute historical_finish_steps against SQLite and check the required pending update with single_write. | retirement_rules::historical_finish_steps
    pub(in crate::mutation_ledger) fn finish(
        db: &Connection,
        scope: &[u8; 8],
        normal: bool,
    ) -> Result<()> {
        for step in historical_finish_steps(normal).into_iter().flatten() {
            match step {
                HistoricalFinish::RecordTerminal => {
                    db.execute(
                        "UPDATE accounting SET reserved=reserved-?,terminal=terminal+1 WHERE singleton=1",
                        [OUTCOME],
                    )
                    .map_err(|_| storage_error())?;
                }
                HistoricalFinish::ReleasePending => {
                    let changed = db
                        .execute(
                            "UPDATE scope_budget SET pending=pending-1 WHERE scope=? AND pending>0",
                            [scope.as_slice()],
                        )
                        .map_err(|_| storage_error())?;
                    if !single_write(changed) {
                        return Err(invalid());
                    }
                }
                HistoricalFinish::RemoveEmptyScope => {
                    // Missing scope rows count as zero. Receipts and authority stay retained.
                    db.execute(
                        "DELETE FROM scope_budget WHERE scope=? AND pending=0 AND processes=0",
                        [scope.as_slice()],
                    )
                    .map_err(|_| storage_error())?;
                }
            }
        }
        Ok(())
    }
}

//! Pending work and process counts survive independently of receipt retention.
use cma_runtime::mutation_receipt::{budget_action, debit_applied, BudgetAction};
use rusqlite::Connection;

use super::{invalid, storage_error};
use crate::failure::Result;
use crate::mutation_journal::Operation;

// formal: core — Route the SQLite reservation to historical accounting or increment operations then pending for this scope. | mutation_receipt::budget_action
pub(super) fn reserve(db: &Connection, scope: &[u8; 8], operation: &Operation) -> Result<bool> {
    if budget_action(schema_version(db)?, None) == BudgetAction::Historical {
        return super::retirement_inventory::accounting::historical_sample::reserve(
            db, scope, operation,
        );
    }
    db.execute(
        "UPDATE accounting SET operations=operations+1 WHERE singleton=1",
        [],
    )
    .map_err(|_| storage_error())?;
    db.execute(
        "INSERT INTO scope_budget VALUES (?,1,0) ON CONFLICT(scope) DO UPDATE SET pending=pending+1",
        [scope.as_slice()],
    ).map_err(|_| storage_error())?;
    Ok(true)
}

// formal: core — Perform the selected accounting write and require the exact pending update count before pruning. | mutation_receipt::debit_applied
pub(super) fn finish(db: &Connection, scope: &[u8; 8], normal: bool) -> Result<()> {
    match budget_action(schema_version(db)?, Some(normal)) {
        BudgetAction::Historical => {
            return super::retirement_inventory::accounting::historical_sample::finish(
                db, scope, normal,
            );
        }
        BudgetAction::Finish => {}
        BudgetAction::Reject | BudgetAction::Reserve => return Err(invalid()),
    }
    db.execute(
        "UPDATE accounting SET terminal=terminal+1 WHERE singleton=1",
        [],
    )
    .map_err(|_| storage_error())?;
    let updated = db
        .execute(
            "UPDATE scope_budget SET pending=pending-1 WHERE scope=? AND pending>0",
            [scope.as_slice()],
        )
        .map_err(|_| storage_error())?;
    if !debit_applied(updated) {
        return Err(invalid());
    }
    db.execute(
        "DELETE FROM scope_budget WHERE scope=? AND pending=0 AND processes=0",
        [scope.as_slice()],
    )
    .map_err(|_| storage_error())?;
    Ok(())
}

// formal: no decision — Read the SQLite schema version and convert database errors.
fn schema_version(db: &Connection) -> Result<i64> {
    db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
        .map_err(|_| storage_error())
}

pub(super) fn revision(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE accounting SET revision=revision+1 WHERE singleton=1",
        [],
    )
    .map_err(|_| storage_error())?;
    Ok(())
}

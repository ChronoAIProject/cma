//! Pending work and process counts survive independently of receipt retention.
use rusqlite::Connection;

use super::{invalid, storage_error};
use crate::failure::Result;
use crate::mutation_journal::Operation;

pub(super) fn reserve(db: &Connection, scope: &[u8; 8], operation: &Operation) -> Result<bool> {
    if historical(db)? {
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

pub(super) fn finish(db: &Connection, scope: &[u8; 8], normal: bool) -> Result<()> {
    if historical(db)? {
        return super::retirement_inventory::accounting::historical_sample::finish(
            db, scope, normal,
        );
    }
    if !normal {
        return Err(invalid());
    }
    db.execute(
        "UPDATE accounting SET terminal=terminal+1 WHERE singleton=1",
        [],
    )
    .map_err(|_| storage_error())?;
    if db
        .execute(
            "UPDATE scope_budget SET pending=pending-1 WHERE scope=? AND pending>0",
            [scope.as_slice()],
        )
        .map_err(|_| storage_error())?
        != 1
    {
        return Err(invalid());
    }
    db.execute(
        "DELETE FROM scope_budget WHERE scope=? AND pending=0 AND processes=0",
        [scope.as_slice()],
    )
    .map_err(|_| storage_error())?;
    Ok(())
}

fn historical(db: &Connection) -> Result<bool> {
    db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
        .map(|version| version == 2)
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

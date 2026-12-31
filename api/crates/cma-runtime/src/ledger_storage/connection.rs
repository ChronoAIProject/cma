use std::fs::File;
use std::path::Path;
use std::time::Duration;

use cma_runtime::ledger_connection_rules::{
    connection_journal, connection_pages, connection_pragma, connection_pragma_name,
    connection_pragma_order, connection_value_limit, sqlite_incremental,
};
use rusqlite::{limits::Limit, Connection, OpenFlags};

use super::{diagnostics, invalid, paths, storage_error, MAX_VALUE_BYTES};
use crate::failure::Result;

const VACUUM_PAGES: u32 = 64;

// formal: core — Check the requested page range before opening the original native store. | ledger_connection_rules::connection_pages
pub(super) fn open(
    directory: &Path,
    create: bool,
    pages: u32,
    vfs: Option<&str>,
) -> Result<(Connection, File)> {
    if !connection_pages(pages) {
        return Err(invalid());
    }
    let lock = paths::prepare(directory, create)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let database = directory.join("ledger.sqlite3");
    let connection = match vfs {
        Some(name) => Connection::open_with_flags_and_vfs(database, flags, name),
        None => Connection::open_with_flags(database, flags),
    }
    .map_err(|_| storage_error())?;
    configure(&connection, pages)?;
    if create {
        initialize_incremental(&connection)?;
    }
    // Hot-journal recovery may run while SQLite first opens the schema. Establish
    // a file and directory barrier before any recovered state can authorize work.
    File::open(directory.join("ledger.sqlite3"))
        .and_then(|file| file.sync_all())
        .map_err(|_| storage_error())?;
    crate::fs_durability::sync_directory(directory).map_err(|_| storage_error())?;
    Ok((connection, lock))
}

// formal: core — Set the incremental mode and hold unless SQLite confirms the requested mode. | ledger_connection_rules::sqlite_incremental
pub(super) fn initialize_incremental(connection: &Connection) -> Result<()> {
    // SQLite can add pointer maps only before the first schema write. A
    // retained database must go through detached format conversion.
    connection
        .pragma_update(None, "auto_vacuum", "INCREMENTAL")
        .map_err(|error| {
            diagnostics::sqlite("storage.incremental.initialize", &error, storage_error)
        })?;
    if !is_incremental(connection)? {
        return Err(invalid());
    }
    Ok(())
}

// formal: core — Check the observed SQLite mode against its exact incremental value. | ledger_connection_rules::sqlite_incremental
pub(super) fn is_incremental(connection: &Connection) -> Result<bool> {
    connection
        .pragma_query_value(None, "auto_vacuum", |row| row.get::<_, u32>(0))
        .map(sqlite_incremental)
        .map_err(|error| diagnostics::sqlite("storage.incremental.readback", &error, storage_error))
}

pub(crate) fn reclaim_incremental(connection: &Connection) -> Result<u32> {
    // SQLite emits a row for each page. Step through the complete statement so
    // finalization cannot stop it early or hide a failure on a later page.
    let reclaim = || -> rusqlite::Result<u32> {
        let mut statement =
            connection.prepare(&format!("PRAGMA incremental_vacuum({VACUUM_PAGES})"))?;
        let mut rows = statement.query([])?;
        let mut reclaimed = 0;
        while rows.next()?.is_some() {
            reclaimed += 1;
        }
        Ok(reclaimed)
    };
    reclaim()
        .map_err(|error| diagnostics::sqlite("storage.incremental.reclaim", &error, storage_error))
}

pub(super) fn configure(connection: &Connection, pages: u32) -> Result<()> {
    let configure = || -> rusqlite::Result<()> {
        connection.busy_timeout(Duration::from_millis(250))?;
        connection.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE_BYTES)?;
        connection.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 64 * 1024)?;
        connection.set_limit(Limit::SQLITE_LIMIT_VARIABLE_NUMBER, 128)?;
        connection.pragma_update(None, "synchronous", "EXTRA")?;
        connection.pragma_update(None, "page_size", 4096)?;
        connection.pragma_update(None, "journal_mode", "DELETE")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.pragma_update(None, "trusted_schema", false)?;
        connection.pragma_update(None, "secure_delete", true)?;
        connection.pragma_update(None, "max_page_count", pages)?;
        connection.pragma_update(None, "cache_size", -2048)?;
        connection.pragma_update(None, "temp_store", "MEMORY")?;
        Ok(())
    };
    configure().map_err(|_| storage_error())?;
    verify(connection, pages)
}

// formal: core — Check the exact journal and ordered SQLite PRAGMA readbacks before admitting the connection. | ledger_connection_rules::connection_pragma
pub(super) fn verify(connection: &Connection, pages: u32) -> Result<()> {
    let read_int = |name| {
        connection
            .pragma_query_value(None, name, |row| row.get::<_, i64>(0))
            .map_err(|_| storage_error())
    };
    let journal = connection
        .pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))
        .map_err(|_| storage_error())?;
    if !connection_journal(journal.as_bytes()) {
        return Err(invalid());
    }
    for pragma in connection_pragma_order() {
        if !connection_pragma(pragma, read_int(connection_pragma_name(pragma))?, pages) {
            return Err(invalid());
        }
    }
    if !connection_value_limit(
        connection
            .limit(Limit::SQLITE_LIMIT_LENGTH)
            .map_err(|_| storage_error())?,
    ) {
        return Err(invalid());
    }
    Ok(())
}

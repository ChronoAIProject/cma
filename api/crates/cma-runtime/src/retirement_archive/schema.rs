use cma_runtime::enforcement::exact_bytes;
use cma_runtime::ledger_archive_rules::{
    archive_schema_fields, archive_schema_layers, archive_schema_pragma,
};
use rusqlite::{params, Connection};

use super::{invalid, storage_error, Version};
use crate::config::RuntimeConfig;
use crate::failure::Result;

const APPLICATION_ID: i64 = 0x434d4152;

const BOUNDED_RECEIPTS: &str = "CREATE TABLE bounded_retirement_receipts (
    operation_id TEXT PRIMARY KEY NOT NULL CHECK(length(operation_id) = 64),
    store_id TEXT NOT NULL CHECK(length(store_id) = 36),
    sha256 TEXT NOT NULL CHECK(length(sha256) = 64),
    payload BLOB NOT NULL CHECK(length(payload) BETWEEN 1 AND 4096)
) STRICT, WITHOUT ROWID;";

// formal: core — Admit only the exact archive schema and retained identity for the supplied version and paths. | ledger_archive_rules::archive_schema_fields
pub(super) fn open(
    db: &mut Connection,
    config: &RuntimeConfig,
    archive_id: &str,
    create: bool,
    version: Version,
) -> Result<()> {
    let id = uuid::Uuid::parse_str(archive_id).map_err(|_| invalid())?;
    if !exact_bytes(id.to_string().as_bytes(), archive_id.as_bytes()) {
        return Err(invalid());
    }
    let home_identity = config.home_identity.as_deref().ok_or_else(invalid)?;
    let layers = archive_schema_layers(version);
    let base = include_str!("schema.sql");
    let extensions = [
        (layers.indexed, include_str!("indexed.sql")),
        (layers.collection, include_str!("collection.sql")),
        (layers.bounded, BOUNDED_RECEIPTS),
    ];
    if create {
        let tx = db.transaction().map_err(|_| storage_error())?;
        tx.execute_batch(base).map_err(|_| storage_error())?;
        for (included, sql) in extensions {
            if included {
                tx.execute_batch(sql).map_err(|_| storage_error())?;
            }
        }
        tx.pragma_update(None, "application_id", APPLICATION_ID)
            .map_err(|_| storage_error())?;
        tx.pragma_update(None, "user_version", version as i64)
            .map_err(|_| storage_error())?;
        tx.execute(
            "INSERT INTO archive_metadata VALUES (1,?,?,?,?,?,?)",
            params![
                archive_id,
                config.sandbox_id,
                home_identity,
                config.state_root.to_str().ok_or_else(invalid)?,
                config.home.to_str().ok_or_else(invalid)?,
                config.checkpoint_root.to_str().ok_or_else(invalid)?,
            ],
        )
        .map_err(|_| storage_error())?;
        tx.commit().map_err(|_| storage_error())?;
    }
    for (name, expected) in [
        ("application_id", APPLICATION_ID),
        ("user_version", version as i64),
    ] {
        let actual: i64 = db
            .pragma_query_value(None, name, |row| row.get(0))
            .map_err(|_| storage_error())?;
        if !archive_schema_pragma(actual, expected) {
            return Err(invalid());
        }
    }
    let mut sql = base.to_owned();
    for (included, extension) in extensions {
        if included {
            sql.push('\n');
            sql.push_str(extension);
        }
    }
    let mut expected = sql
        .split(';')
        .map(str::trim)
        .filter(|sql| !sql.is_empty())
        .map(|sql| {
            let mut words = sql.split_whitespace();
            words.find(|word| matches!(*word, "TABLE" | "INDEX"));
            let name = words.next().unwrap().split('(').next().unwrap();
            (name.to_owned(), sql.to_owned())
        })
        .collect::<Vec<_>>();
    expected.sort();
    // SQLite reserves sqlite_ names. Escape the literal underscore in LIKE.
    let actual = db
        .prepare("SELECT name,sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite!_%' ESCAPE '!' ORDER BY name LIMIT ?")
        .map_err(|_| invalid())?
        .query_map([(expected.len() + 1) as i64], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|_| invalid())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| invalid())?;
    let actual_fields: Vec<&[u8]> = actual
        .iter()
        .flat_map(|(name, sql)| [name.as_bytes(), sql.as_bytes()])
        .collect();
    let expected_fields: Vec<&[u8]> = expected
        .iter()
        .flat_map(|(name, sql)| [name.as_bytes(), sql.as_bytes()])
        .collect();
    if !archive_schema_fields(&actual_fields, &expected_fields) {
        return Err(invalid());
    }
    let expected_metadata = [
        archive_id.as_bytes(),
        config.sandbox_id.as_bytes(),
        home_identity.as_bytes(),
        config.state_root.to_str().ok_or_else(invalid)?.as_bytes(),
        config.home.to_str().ok_or_else(invalid)?.as_bytes(),
        config
            .checkpoint_root
            .to_str()
            .ok_or_else(invalid)?
            .as_bytes(),
    ];
    let matched = db
        .query_row(
            "SELECT archive_id,sandbox,home,state_root,home_root,transfer_root FROM archive_metadata WHERE singleton=1",
            [],
            |row| {
                let observed = [
                    row.get_ref(0)?,
                    row.get_ref(1)?,
                    row.get_ref(2)?,
                    row.get_ref(3)?,
                    row.get_ref(4)?,
                    row.get_ref(5)?,
                ];
                let fields = observed
                    .each_ref()
                    .map(|value| value.as_str().ok().map(str::as_bytes));
                let [Some(archive), Some(sandbox), Some(home), Some(state), Some(home_root), Some(transfer)] = fields else {
                    return Ok(false);
                };
                Ok(archive_schema_fields(
                    &[archive, sandbox, home, state, home_root, transfer],
                    &expected_metadata,
                ))
            },
        )
        .map_err(|_| invalid())?;
    if !matched {
        return Err(invalid());
    }
    Ok(())
}

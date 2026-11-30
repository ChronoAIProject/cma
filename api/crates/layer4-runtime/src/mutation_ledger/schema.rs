use rusqlite::{params, Connection};

use super::{fence, invalid, storage_error};
use crate::config::RuntimeConfig;
use crate::failure::Result;

const APPLICATION_ID: i64 = 0x434d4132;
const HISTORICAL_VERSION: i64 = 2;
const VERSION: i64 = 4;

const HISTORICAL_CLEANUP: &str = r#"CREATE TABLE cleanup_budget (
    scope BLOB NOT NULL CHECK(length(scope) = 8),
    resource TEXT NOT NULL CHECK(length(resource) BETWEEN 1 AND 65536),
    available INTEGER NOT NULL CHECK(available IN (0,1)),
    PRIMARY KEY(scope, resource)
) STRICT, WITHOUT ROWID;;"#;

pub(super) fn open(db: &mut Connection, config: &RuntimeConfig, create: bool) -> Result<()> {
    open_guarded(db, config, create, None)
}

pub(super) fn open_guarded(
    db: &mut Connection,
    config: &RuntimeConfig,
    create: bool,
    guard: Option<&crate::ledger_format::Guard>,
) -> Result<()> {
    if create {
        initialize(db, config, "fresh")?;
    }
    verify_schema(db)?;
    let (generation, admission) = identity(db, config)?;
    if admission != "fresh" {
        return Err(crate::failure::RuntimeError::rejected(
            "mutation_ledger_import_held",
            "imported runtime mutation ledger requires reviewed release authority",
        ));
    }
    if let Some(guard) = guard {
        let store: Vec<u8> = db
            .query_row(
                "SELECT store_id FROM metadata WHERE singleton=1",
                [],
                |row| row.get(0),
            )
            .map_err(|_| invalid())?;
        guard.opening(&store, fence::decode(&generation)?)?;
    }
    db.execute(
        "UPDATE metadata SET generation=? WHERE singleton=1",
        [fence::encode(config.generation).as_slice()],
    )
    .map_err(|_| storage_error())?;
    Ok(())
}

fn identity(db: &Connection, config: &RuntimeConfig) -> Result<(Vec<u8>, String)> {
    let (sandbox, home, generation): (String, String, Vec<u8>) = db
        .query_row(
            "SELECT sandbox, home, generation FROM metadata WHERE singleton = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|_| invalid())?;
    if sandbox != config.sandbox_id
        || home != config.home_identity.clone().unwrap_or_default()
        || fence::decode(&generation)? > config.generation
    {
        return Err(invalid());
    }
    let (state, home, transfer, admission): (String, String, String, String) = db
        .query_row(
            "SELECT state_root,home_root,transfer_root,admission FROM metadata WHERE singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|_| invalid())?;
    if std::path::Path::new(&state) != config.state_root
        || std::path::Path::new(&home) != config.home
        || std::path::Path::new(&transfer) != config.checkpoint_root
    {
        return Err(invalid());
    }
    Ok((generation, admission))
}

/// Upgrade only a detached copy under the format publisher's exclusive lock.
/// Its verified source stays recoverable until the publisher commits its intent.
pub(super) fn upgrade_staged(
    db: &mut Connection,
    config: &RuntimeConfig,
    store: &str,
) -> Result<()> {
    let store = uuid::Uuid::parse_str(store).map_err(|_| invalid())?;
    let existing: Vec<u8> = db
        .query_row("SELECT store_id FROM metadata WHERE singleton=1", [], |r| {
            r.get(0)
        })
        .map_err(|_| invalid())?;
    let (_, admission) = identity(db, config)?;
    if existing != store.as_bytes() || admission != "fresh" {
        return Err(invalid());
    }
    let version: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|_| storage_error())?;
    if version == VERSION {
        verify_schema(db)?;
        return quick_check(db);
    }
    verify_historical(db)?;
    quick_check(db)?;

    // SQLite can only convert a populated database to auto-vacuum before a
    // VACUUM. The format marker stays historical until the schema commits.
    db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM")
        .map_err(|_| storage_error())?;
    let tx = db.transaction().map_err(|_| storage_error())?;
    let (_, fenced) = include_str!("schema.sql")
        .split_once("CREATE TABLE mutation_scopes")
        .ok_or_else(invalid)?;
    tx.execute_batch(&format!("CREATE TABLE mutation_scopes{fenced}"))
        .map_err(|_| storage_error())?;
    // The previous schema had no completion sequence. Its exact process and
    // retirement provenance remains available for the historical readers.
    tx.execute_batch(
        "DROP TABLE cleanup_budget;
         UPDATE accounting SET reserved=0;
         UPDATE operations SET normal=1 WHERE status IN (0,1) AND normal=0;
         DELETE FROM scope_budget;
         INSERT INTO scope_budget
         SELECT scope,sum(pending),sum(processes) FROM (
             SELECT scope,1 AS pending,0 AS processes FROM operations WHERE status IN (0,1)
             UNION ALL SELECT scope,0,1 FROM logical_processes
         ) GROUP BY scope;",
    )
    .map_err(|_| storage_error())?;
    tx.pragma_update(None, "user_version", VERSION)
        .map_err(|_| storage_error())?;
    verify_schema(&tx)?;
    quick_check(&tx)?;
    tx.commit().map_err(|_| storage_error())
}

fn quick_check(db: &Connection) -> Result<()> {
    let integrity: String = db
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(|_| storage_error())?;
    if integrity != "ok" {
        return Err(invalid());
    }
    Ok(())
}

fn definitions(db: &Connection) -> Result<Vec<(String, String)>> {
    let mut statement = db.prepare("SELECT name, sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY name LIMIT 25")
        .map_err(|_| invalid())?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| invalid())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| invalid())?;
    if rows.len() > 24
        || rows
            .iter()
            .any(|(name, sql): &(String, String)| name.len() > 256 || sql.len() > 65536)
    {
        return Err(invalid());
    }
    Ok(rows)
}

fn initialize(db: &mut Connection, config: &RuntimeConfig, admission: &str) -> Result<()> {
    db.pragma_update(None, "auto_vacuum", "INCREMENTAL")
        .map_err(|_| storage_error())?;
    initialize_format(db, config, admission, include_str!("schema.sql"), VERSION)
}

fn initialize_format(
    db: &mut Connection,
    config: &RuntimeConfig,
    admission: &str,
    sql: &str,
    version: i64,
) -> Result<()> {
    let transaction = db.transaction().map_err(|_| storage_error())?;
    transaction
        .execute_batch(sql)
        .map_err(|_| storage_error())?;
    transaction
        .pragma_update(None, "application_id", APPLICATION_ID)
        .map_err(|_| storage_error())?;
    transaction
        .pragma_update(None, "user_version", version)
        .map_err(|_| storage_error())?;
    transaction
        .execute(
            "INSERT INTO metadata VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                config.sandbox_id,
                config.home_identity.clone().unwrap_or_default(),
                fence::encode(config.generation).as_slice(),
                config.state_root.to_str().ok_or_else(invalid)?,
                config.home.to_str().ok_or_else(invalid)?,
                config.checkpoint_root.to_str().ok_or_else(invalid)?,
                uuid::Uuid::new_v4().as_bytes().as_slice(),
                admission
            ],
        )
        .map_err(|_| storage_error())?;
    transaction
        .execute("INSERT INTO accounting VALUES (1,0,0,0,0,0)", [])
        .map_err(|_| storage_error())?;
    transaction.commit().map_err(|_| storage_error())?;
    Ok(())
}

pub(super) fn initialize_held(db: &mut Connection, config: &RuntimeConfig) -> Result<()> {
    initialize(db, config, "import_held")
}

fn verify_schema(db: &Connection) -> Result<()> {
    let read = |name| {
        db.pragma_query_value(None, name, |row| row.get::<_, i64>(0))
            .map_err(|_| storage_error())
    };
    if read("application_id")? != APPLICATION_ID
        || read("user_version")? != VERSION
        || read("auto_vacuum")? != 2
    {
        return Err(invalid());
    }
    verify_definitions(db, false)
}

fn verify_definitions(db: &Connection, historical: bool) -> Result<()> {
    // Compare the complete private schema, including constraints and indexes.
    let sql = include_str!("schema.sql");
    let expected = if historical {
        format!(
            "{}\n{HISTORICAL_CLEANUP}",
            sql.split("CREATE TABLE mutation_scopes")
                .next()
                .ok_or_else(invalid)?
        )
    } else {
        sql.into()
    };
    let mut expected = expected
        .split(';')
        .map(str::trim)
        .filter(|sql| !sql.is_empty())
        .map(|sql| {
            (
                sql.split_whitespace()
                    .nth(if sql.starts_with("CREATE UNIQUE INDEX") {
                        3
                    } else {
                        2
                    })
                    .unwrap()
                    .to_owned(),
                sql.to_owned(),
            )
        })
        .collect::<Vec<_>>();
    expected.sort();
    if definitions(db)? != expected {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn verify_historical(db: &Connection) -> Result<()> {
    let read = |name| {
        db.pragma_query_value(None, name, |row| row.get::<_, i64>(0))
            .map_err(|_| storage_error())
    };
    if read("application_id")? != APPLICATION_ID || read("user_version")? != HISTORICAL_VERSION {
        return Err(invalid());
    }
    verify_definitions(db, true)
}

#[cfg(test)]
pub(super) fn open_historical_fixture(
    db: &mut Connection,
    config: &RuntimeConfig,
    create: bool,
) -> Result<()> {
    if create {
        let historical = include_str!("schema.sql")
            .split("CREATE TABLE mutation_scopes")
            .next()
            .ok_or_else(invalid)?;
        initialize_format(
            db,
            config,
            "fresh",
            &format!("{historical}\n{HISTORICAL_CLEANUP}"),
            HISTORICAL_VERSION,
        )?;
    }
    verify_historical(db)?;
    db.execute(
        "UPDATE metadata SET generation=? WHERE singleton=1",
        [fence::encode(config.generation).as_slice()],
    )
    .map_err(|_| storage_error())?;
    Ok(())
}

/// Inspection only: never initialize schema, normalize a generation or publish a barrier.
pub(super) fn verify_fresh(db: &Connection, config: &RuntimeConfig, store: &str) -> Result<()> {
    verify_schema(db)?;
    let store = uuid::Uuid::parse_str(store).map_err(|_| invalid())?;
    let exact: bool = db.query_row(
        "SELECT count(*)=1 AND coalesce(min(singleton=1 AND sandbox=? AND home=? AND generation=? AND state_root=? AND home_root=? AND transfer_root=? AND store_id=? AND admission='fresh'),0) FROM metadata",
        params![config.sandbox_id, config.home_identity.clone().unwrap_or_default(),
            fence::encode(config.generation).as_slice(), config.state_root.to_str().ok_or_else(invalid)?,
            config.home.to_str().ok_or_else(invalid)?, config.checkpoint_root.to_str().ok_or_else(invalid)?,
            store.as_bytes().as_slice()], |row| row.get(0),
    ).map_err(|_| invalid())?;
    let zero: bool = db.query_row(
        "SELECT count(*)=1 AND coalesce(min(singleton=1 AND revision=0 AND reserved=0 AND operations=0 AND authority=0 AND terminal=0),0) FROM accounting",
        [], |row| row.get(0),
    ).map_err(|_| invalid())?;
    let effects: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM authority) OR EXISTS(SELECT 1 FROM scope_budget) OR EXISTS(SELECT 1 FROM operations) OR EXISTS(SELECT 1 FROM logical_processes) OR EXISTS(SELECT 1 FROM mutation_scopes) OR EXISTS(SELECT 1 FROM mutation_origins) OR EXISTS(SELECT 1 FROM mutation_receipts)",
        [], |row| row.get(0),
    ).map_err(|_| invalid())?;
    if !exact || !zero || effects {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutation_ledger::{
        tests::{close, Fixture},
        Ledger,
    };

    #[tokio::test]
    async fn v4_ring_migration_keeps_authority_after_interrupted_conversion() {
        let source = Fixture::new();
        let ledger = source.open_historical(true).await;
        let store = ledger.store_id().await.unwrap();
        ledger.admit(u64::MAX, vec![close()]).await.unwrap();
        let started = ledger.begin(close()).await.unwrap().record;
        ledger.close().await.unwrap();

        let stage = Fixture::new();
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(stage.database())
            .unwrap();
        for file in ["ledger.sqlite3", "emergency.reserve", "writer.lock"] {
            std::fs::copy(source.database().join(file), stage.database().join(file)).unwrap();
        }
        let candidate = stage.database().join("ledger.sqlite3");
        let config = source.config.clone();
        {
            let mut db = Connection::open(&candidate).unwrap();
            db.execute_batch(
                "CREATE TEMP TRIGGER stop_conversion BEFORE UPDATE ON accounting
                 BEGIN SELECT RAISE(ABORT,'synthetic interruption'); END",
            )
            .unwrap();
            assert_eq!(
                upgrade_staged(&mut db, &config, &store).unwrap_err().code,
                "mutation_ledger_storage_hold"
            );
            verify_historical(&db).unwrap();
        }
        let old = source.open_historical(false).await;
        assert_eq!(old.store_id().await.unwrap(), store);
        assert_eq!(old.recovery_fence(close()).await.unwrap(), Some(u64::MAX));
        assert_eq!(old.test_record(close()).await.unwrap(), started);
        old.close().await.unwrap();

        for _ in 0..2 {
            Ledger::upgrade_staged_indexed_copy(
                stage.database(),
                config.clone(),
                32_768,
                store.clone(),
            )
            .await
            .unwrap();
        }
        let ledger = Ledger::open(stage.database(), config, false, 32_768)
            .await
            .unwrap();
        assert_eq!(ledger.store_id().await.unwrap(), store);
        assert_eq!(
            ledger.recovery_fence(close()).await.unwrap(),
            Some(u64::MAX)
        );
        assert_eq!(ledger.test_record(close()).await.unwrap(), started);
        assert_eq!(ledger.snapshot().await.unwrap().pending, 1);
        ledger.close().await.unwrap();
        let db = Connection::open(&candidate).unwrap();
        verify_schema(&db).unwrap();
    }
}

#[cfg(test)]
#[tokio::test]
async fn v4_home_replay_survives_replacement_but_runtime_receipt_does_not() {
    use super::{MutationEntry, MutationLifetime, MutationOutcome, MutationScope};

    let fixture = super::tests::Fixture::new();
    let workspace = MutationScope::Workspace {
        workspace: "workspace".into(),
    };
    let ledger = super::Ledger::open(fixture.database(), fixture.config.clone(), true, 32_768)
        .await
        .unwrap();
    let mut home = super::ring_tests::mutation(workspace.clone(), 1, "home");
    home.lifetime = MutationLifetime::Home;
    let runtime = super::ring_tests::mutation(workspace, 2, "runtime");
    let receipt = serde_json::json!({"verified":true});
    for request in [home.clone(), runtime.clone()] {
        let permit = ledger.admit_mutation(2, request).await.unwrap().unwrap();
        ledger.begin_mutation(&permit).await.unwrap().unwrap();
        ledger
            .finish_mutation(
                &permit,
                MutationOutcome::Completed {
                    receipt: receipt.clone(),
                },
            )
            .await
            .unwrap()
            .unwrap();
    }
    ledger.close().await.unwrap();

    let mut config = fixture.config.clone();
    config.generation += 1;
    let ledger = super::Ledger::open(fixture.database(), config, false, 32_768)
        .await
        .unwrap();
    let retained = ledger.admit_mutation(3, home).await.unwrap().unwrap();
    assert!(matches!(
        ledger.begin_mutation(&retained).await.unwrap().unwrap(),
        MutationEntry::Settled(MutationOutcome::Completed { receipt: actual }) if actual == receipt
    ));
    assert_eq!(
        ledger.admit_mutation(3, runtime).await.unwrap_err().code,
        "runtime_mutation_generation_changed"
    );
    ledger.close().await.unwrap();
}

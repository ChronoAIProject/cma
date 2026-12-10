use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;

use super::{connection, invalid, probe, storage_error, Storage};

pub(super) struct Fixture(pub(super) PathBuf);
impl Fixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-ledger-storage-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }

    pub(super) fn database(&self) -> PathBuf {
        self.0.join("database")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[tokio::test]
async fn probe_commits_reopens_and_refuses_an_existing_destination() {
    let fixture = Fixture::new();
    probe(&fixture.database()).await.unwrap();
    let before = std::fs::read(fixture.database().join("ledger.sqlite3")).unwrap();
    assert!(probe(&fixture.database()).await.is_err());
    assert_eq!(
        before,
        std::fs::read(fixture.database().join("ledger.sqlite3")).unwrap()
    );
    assert!(before.windows(6).any(|value| value == b"SQLite"));
}

#[tokio::test]
async fn connection_pragmas_are_verified_and_wrong_durability_is_refused() {
    let fixture = Fixture::new();
    let storage = Storage::open(fixture.database(), true, 32).await.unwrap();
    storage
        .call(|db| {
            connection::verify(db, 32)?;
            db.pragma_update(None, "synchronous", "FULL").unwrap();
            assert!(connection::verify(db, 32).is_err());
            db.pragma_update(None, "synchronous", "EXTRA").unwrap();
            connection::verify(db, 32)?;
            db.pragma_update(None, "foreign_keys", false).unwrap();
            assert!(connection::verify(db, 32).is_err());
            Ok(())
        })
        .await
        .unwrap();
    storage.close().await.unwrap();
    let reopened = Storage::open(fixture.database(), false, 32).await.unwrap();
    reopened
        .call(|db| connection::verify(db, 32))
        .await
        .unwrap();
    reopened.close().await.unwrap();
}

#[tokio::test]
async fn incremental_vacuum_reclaims_bounded_pages_and_keeps_live_rows() {
    let fixture = Fixture::new();
    let storage = Storage::open(fixture.database(), true, 512).await.unwrap();
    storage
        .call(|db| {
            assert!(connection::is_incremental(db)?);
            db.execute_batch(
                "CREATE TABLE records (id INTEGER PRIMARY KEY, fence BLOB, payload BLOB) STRICT;
                 INSERT INTO records VALUES (1, x'8000000000000001', x'01');
                 WITH RECURSIVE n(i) AS (VALUES(2) UNION ALL SELECT i+1 FROM n WHERE i < 140)
                 INSERT INTO records SELECT i, x'01', zeroblob(4096) FROM n;
                 DELETE FROM records WHERE id > 1;",
            )
            .unwrap();
            Ok(())
        })
        .await
        .unwrap();
    let path = fixture.database().join("ledger.sqlite3");
    let before = std::fs::metadata(&path).unwrap().len();
    assert_eq!(
        storage
            .call(|db| connection::reclaim_incremental(db))
            .await
            .unwrap(),
        64
    );
    let after = std::fs::metadata(&path).unwrap().len();
    assert!(after < before);
    assert!(before - after <= 65 * 4096);
    storage.close().await.unwrap();

    let storage = Storage::open(fixture.database(), false, 512).await.unwrap();
    storage
        .call(|db| {
            assert!(connection::is_incremental(db)?);
            let retained: (i64, Vec<u8>, Vec<u8>) = db
                .query_row("SELECT count(*), fence, payload FROM records", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .unwrap();
            assert_eq!(
                retained,
                (1, 0x8000_0000_0000_0001u64.to_be_bytes().to_vec(), vec![1])
            );
            Ok(())
        })
        .await
        .unwrap();
    storage.close().await.unwrap();
}

#[tokio::test]
async fn incremental_vacuum_propagates_a_real_sqlite_failure() {
    use super::fault_vfs::{Event, Vfs};

    let fixture = Fixture::new();
    let faulty = Vfs::new();
    let storage = Storage::open_fault_vfs(fixture.database(), true, 512, faulty.name())
        .await
        .unwrap();
    storage
        .call(|db| {
            db.execute_batch(
                "CREATE TABLE retained (value INTEGER NOT NULL);
             INSERT INTO retained VALUES (7);
             CREATE TABLE disposable (payload BLOB);
             INSERT INTO disposable VALUES (zeroblob(524288)); DROP TABLE disposable;",
            )
            .map_err(|_| storage_error())
        })
        .await
        .unwrap();
    faulty.state.arm(Event::JournalWrite);
    let error = storage
        .call(|db| connection::reclaim_incremental(db))
        .await
        .unwrap_err();
    assert_eq!(error.code, "mutation_ledger_storage_hold");
    assert!(faulty.state.events().contains(&Event::JournalWrite));
    storage.close().await.unwrap();
    assert_eq!(super::reserve::remaining(&fixture.database()).unwrap(), 0);

    let restored = Storage::open(fixture.database(), false, 512).await.unwrap();
    restored
        .call(|db| {
            let value = db
                .query_row("SELECT value FROM retained", [], |row| row.get::<_, i64>(0))
                .map_err(|_| invalid())?;
            assert_eq!(value, 7);
            Ok(())
        })
        .await
        .unwrap();
    restored.close().await.unwrap();
}

#[tokio::test]
async fn lifetime_writer_lock_prevents_a_second_connection_and_releases_on_close() {
    let fixture = Fixture::new();
    let storage = Storage::open(fixture.database(), true, 32).await.unwrap();
    let error = Storage::open(fixture.database(), false, 32)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "mutation_ledger_writer_held");
    storage.close().await.unwrap();
    Storage::open(fixture.database(), false, 32)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
}

#[tokio::test]
async fn strict_values_unsigned_blob_fences_and_failed_transactions_survive_reopen() {
    let fixture = Fixture::new();
    probe(&fixture.database()).await.unwrap();
    let storage = Storage::open(fixture.database(), false, 256).await.unwrap();
    storage
        .call(|db| {
            assert!(db.execute("UPDATE probe SET fence = 1", []).is_err());
            assert!(db.execute("UPDATE probe SET fence = x'01'", []).is_err());
            let transaction = db.transaction().unwrap();
            transaction
                .execute("UPDATE probe SET fence = x'8000000000000000'", [])
                .unwrap();
            drop(transaction);
            let fence: Vec<u8> = db
                .query_row("SELECT fence FROM probe", [], |row| row.get(0))
                .unwrap();
            assert_eq!(fence, u64::MAX.to_be_bytes());
            Ok(())
        })
        .await
        .unwrap();
    storage.close().await.unwrap();
}

#[tokio::test]
async fn page_and_value_limits_fail_without_losing_committed_data() {
    let fixture = Fixture::new();
    let storage = Storage::open(fixture.database(), true, 16).await.unwrap();
    storage
        .call(|db| {
            db.execute_batch(
                "CREATE TABLE values_test (bytes BLOB NOT NULL) STRICT;
                              INSERT INTO values_test VALUES (x'01');",
            )
            .unwrap();
            assert!(db
                .execute("INSERT INTO values_test VALUES (zeroblob(100000))", [])
                .is_err());
            assert!(db
                .query_row("SELECT zeroblob(2097153)", [], |row| row
                    .get::<_, Vec<u8>>(0))
                .is_err());
            let count: i64 = db
                .query_row("SELECT count(*) FROM values_test", [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 1);
            Ok(())
        })
        .await
        .unwrap();
    storage.close().await.unwrap();
    Storage::open(fixture.database(), false, 16)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
}

#[tokio::test]
async fn unsafe_paths_unknown_files_and_invalid_limits_refuse() {
    let fixture = Fixture::new();
    assert!(Storage::open(fixture.database(), true, 0).await.is_err());
    assert!(!fixture.database().exists());
    assert!(Storage::open(fixture.database(), false, 32).await.is_err());
    probe(&fixture.database()).await.unwrap();
    symlink(fixture.database(), fixture.0.join("alias")).unwrap();
    assert!(Storage::open(fixture.0.join("alias"), false, 256)
        .await
        .is_err());
    std::fs::write(fixture.database().join("unexpected"), b"content").unwrap();
    assert!(Storage::open(fixture.database(), false, 256).await.is_err());
    std::fs::remove_file(fixture.database().join("unexpected")).unwrap();
    std::fs::set_permissions(fixture.database(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Storage::open(fixture.database(), false, 256).await.is_err());
}

#[tokio::test]
async fn symlinked_or_hardlinked_database_and_journal_are_not_opened() {
    for name in [
        "ledger.sqlite3",
        "ledger.sqlite3-journal",
        "writer.lock",
        "emergency.reserve",
    ] {
        let fixture = Fixture::new();
        probe(&fixture.database()).await.unwrap();
        let destination = fixture.database().join(name);
        if destination.exists() {
            std::fs::rename(&destination, fixture.0.join("outside")).unwrap();
        } else {
            std::fs::write(fixture.0.join("outside"), b"kept").unwrap();
        }
        symlink(fixture.0.join("outside"), &destination).unwrap();
        assert!(Storage::open(fixture.database(), false, 256).await.is_err());
        std::fs::remove_file(&destination).unwrap();
        std::fs::hard_link(fixture.0.join("outside"), &destination).unwrap();
        assert!(Storage::open(fixture.database(), false, 256).await.is_err());
    }
}

#[tokio::test]
async fn cancelled_wait_does_not_cancel_an_admitted_transaction() {
    let fixture = Fixture::new();
    let storage = Storage::open(fixture.database(), true, 32).await.unwrap();
    let (started, observed) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let mut transaction = Box::pin(storage.call(move |db| {
        started.send(()).unwrap();
        wait.recv().unwrap();
        db.execute_batch(
            "CREATE TABLE committed (value INTEGER); INSERT INTO committed VALUES (1);",
        )
        .map_err(|_| storage_error())
    }));
    tokio::select! {
        result = &mut transaction => panic!("unexpected early result {result:?}"),
        result = observed => result.unwrap(),
    }
    // Drop the caller future after acceptance, then let the worker finish.
    drop(transaction);
    release.send(()).unwrap();
    storage
        .call(|db| {
            let value: i64 = db
                .query_row("SELECT value FROM committed", [], |r| r.get(0))
                .map_err(|_| storage_error())?;
            if value != 1 {
                return Err(invalid());
            }
            Ok(())
        })
        .await
        .unwrap();
    storage.close().await.unwrap();
}

#[tokio::test]
async fn worker_queue_is_bounded_and_never_reports_raw_storage_errors() {
    let fixture = Fixture::new();
    let storage = Storage::open(fixture.database(), true, 32).await.unwrap();
    let (started, observed) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    storage
        .send(super::Message::Work(Box::new(move |_| {
            let _ = started.send(());
            wait.recv().unwrap();
        })))
        .unwrap();
    observed.await.unwrap();
    for _ in 0..super::QUEUE_LIMIT {
        storage
            .send(super::Message::Work(Box::new(|_| {})))
            .unwrap();
    }
    let error = storage.call(|_| Ok(())).await.unwrap_err();
    assert_eq!(error.code, "mutation_ledger_busy");
    assert!(!error.retryable);
    release.send(()).unwrap();
    // Wait for all queued work before requesting close.
    loop {
        match storage.call(|_| Err::<(), _>(storage_error())).await {
            Err(error) if error.code == "mutation_ledger_busy" => tokio::task::yield_now().await,
            Err(error) => {
                assert_eq!(
                    error.detail,
                    "runtime mutation ledger storage requires verification"
                );
                break;
            }
            Ok(()) => panic!("unexpected success"),
        }
    }
    storage.close().await.unwrap();
}

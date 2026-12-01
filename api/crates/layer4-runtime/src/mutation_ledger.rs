//! Indexed authority, private to the runtime. Serving integration is explicit.
mod authority;
mod budget;
#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod fault_tests;
mod fence;
pub(crate) mod import;
mod journal;
#[cfg(test)]
mod journal_tests;
#[cfg(test)]
pub(crate) mod lifecycle_tests;
mod observation;
mod processes;
mod queries;
#[cfg(test)]
mod queries_tests;
pub(crate) mod retirement_inventory;
pub(crate) use queries::ProcessFilter;
#[cfg(test)]
mod processes_tests;
// The fenced runtime dispatcher consumes this interface at the Pod A cutover.
mod ring;
#[cfg(test)]
mod ring_tests;
pub(crate) use fence::{Descendants, MutationLifetime, MutationScope};
pub(crate) use journal::MutationOutcome;
pub(crate) use ring::{Fenced, Mutation, MutationEntry, MutationPermit};
mod schema;
#[cfg(test)]
mod scope_budget_tests;
#[cfg(test)]
mod tests;

use std::fs::{File, OpenOptions};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::ledger_storage::Storage;
use crate::mutation_journal::Operation;

pub(crate) struct Ledger {
    storage: Storage,
    config: Arc<RuntimeConfig>,
    directory: PathBuf,
    guard: Option<Arc<crate::ledger_format::Guard>>,
}

/// Reopen authority issued only for an exclusively created historical sample.
#[allow(dead_code)] // Consumed by the retention qualification probe at integration.
pub(crate) struct HistoricalSampleReopen {
    path: PathBuf,
    config: Arc<RuntimeConfig>,
    pages: u32,
    store_id: String,
    entries: Arc<[File; 3]>,
}

const SAMPLE_ENTRIES: [&str; 3] = ["", "ledger.sqlite3", "writer.lock"];

impl Ledger {
    pub(crate) fn verify_fresh_publication(
        db: &rusqlite::Connection,
        config: &RuntimeConfig,
        store: &str,
    ) -> Result<()> {
        schema::verify_fresh(db, config, store)
    }

    /// The format publisher owns source validation, stage isolation and durable rename.
    #[allow(dead_code)]
    pub(crate) async fn upgrade_staged_indexed_copy(
        stage: PathBuf,
        config: RuntimeConfig,
        pages: u32,
        source_store: String,
    ) -> Result<()> {
        let storage = Storage::open(stage, false, pages)
            .await?
            .validate(move |db| schema::upgrade_staged(db, &config, &source_store))
            .await?;
        storage.close().await
    }

    /// Create an isolated sample for the shipped retirement probe.
    /// Storage refuses any existing path before opening its database.
    #[allow(dead_code)] // Called by the retirement probe at Pod A integration.
    pub(crate) async fn create_historical_sample(
        path: PathBuf,
        config: RuntimeConfig,
        pages: u32,
    ) -> Result<Self> {
        let expected = config.clone();
        let storage = Storage::open(path.clone(), true, pages)
            .await?
            .validate(move |db| schema::create_historical_sample(db, &expected))
            .await?;
        Ok(Self {
            storage,
            directory: path,
            config: Arc::new(config),
            guard: None,
        })
    }

    #[allow(dead_code)] // Consumed by the retention qualification probe at integration.
    pub(crate) async fn create_historical_sample_with_reopen(
        path: PathBuf,
        config: RuntimeConfig,
        pages: u32,
    ) -> Result<(Self, HistoricalSampleReopen)> {
        let ledger = Self::create_historical_sample(path.clone(), config, pages).await?;
        let pin = |name| {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(sample_entry(&path, name))
                .map_err(|_| invalid())
        };
        let entries = Arc::new([
            pin(SAMPLE_ENTRIES[0])?,
            pin(SAMPLE_ENTRIES[1])?,
            pin(SAMPLE_ENTRIES[2])?,
        ]);
        let store_id = ledger.store_id().await?;
        let capability = HistoricalSampleReopen {
            path,
            config: Arc::clone(&ledger.config),
            pages,
            store_id,
            entries,
        };
        Ok((ledger, capability))
    }

    #[allow(dead_code)] // Consumed by the retention qualification probe at integration.
    pub(crate) async fn reopen_historical_sample(sample: &HistoricalSampleReopen) -> Result<Self> {
        verify_sample_entries(&sample.path, &sample.entries)?;
        let path = sample.path.clone();
        let config = Arc::clone(&sample.config);
        let store_id = sample.store_id.clone();
        let entries = Arc::clone(&sample.entries);
        let storage = Storage::open(path.clone(), false, sample.pages)
            .await?
            .validate(move |db| {
                verify_sample_entries(&path, &entries)?;
                schema::verify_historical_sample(db, &config, &store_id)
            })
            .await?;
        Ok(Self {
            storage,
            directory: sample.path.clone(),
            config: Arc::clone(&sample.config),
            guard: None,
        })
    }

    pub(crate) async fn open(
        path: PathBuf,
        config: RuntimeConfig,
        create: bool,
        pages: u32,
    ) -> Result<Self> {
        let storage = Storage::open(path.clone(), create, pages).await?;
        let expected = config.clone();
        let storage = storage
            .validate(move |db| schema::open(db, &expected, create))
            .await?;
        Ok(Self {
            storage,
            directory: path,
            guard: None,
            config: Arc::new(config),
        })
    }

    pub(crate) async fn open_guarded(
        path: PathBuf,
        config: RuntimeConfig,
        pages: u32,
        guard: Arc<crate::ledger_format::Guard>,
    ) -> Result<Self> {
        let storage =
            Storage::open_with_lock(path.clone(), pages, Arc::clone(&guard.writer)).await?;
        let expected = config.clone();
        let proof = Arc::clone(&guard);
        let storage = storage
            .validate(move |db| schema::open_guarded(db, &expected, false, Some(&proof)))
            .await?;
        Ok(Self {
            storage,
            directory: path,
            config: Arc::new(config),
            guard: Some(guard),
        })
    }

    pub(crate) fn verify(&self) -> Result<()> {
        if let Some(guard) = &self.guard {
            guard.verify()?;
        }
        Ok(())
    }

    pub(crate) async fn store_id(&self) -> Result<String> {
        self.storage
            .call(|db| {
                let bytes: Vec<u8> = db
                    .query_row(
                        "SELECT store_id FROM metadata WHERE singleton=1",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|_| invalid())?;
                uuid::Uuid::from_slice(&bytes)
                    .map(|id| id.to_string())
                    .map_err(|_| invalid())
            })
            .await
    }

    pub(crate) async fn admit(&self, fence: u64, operations: Vec<Operation>) -> Result<()> {
        self.verify()?;
        if operations.is_empty() || operations.len() > 2 || fence == 0 {
            return Err(invalid());
        }
        for operation in &operations {
            crate::mutation_journal::validate_operation(&self.config, operation)?;
        }
        let config = Arc::clone(&self.config);
        let directory = self.directory.clone();
        self.storage
            .call(move |db| {
                let transaction = db.transaction().map_err(|_| storage_error())?;
                let mut new_normal = false;
                for operation in &operations {
                    authority::admit(&transaction, &config, fence, operation)?;
                    new_normal |= journal::reserve(&transaction, &config, operation)?;
                }
                if new_normal {
                    crate::ledger_storage::reserve::require(&directory)?;
                }
                budget::revision(&transaction)?;
                transaction.commit().map_err(|_| storage_error())
            })
            .await
    }

    pub(crate) async fn close(self) -> Result<()> {
        self.storage.close().await
    }

    pub(crate) async fn begin(&self, operation: Operation) -> Result<journal::Entry> {
        self.verify()?;
        crate::mutation_journal::validate_operation(&self.config, &operation)?;
        let config = Arc::clone(&self.config);
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                let entry = journal::begin(&tx, &config, &operation)?;
                budget::revision(&tx)?;
                tx.commit().map_err(|_| storage_error())?;
                Ok(entry)
            })
            .await
    }

    pub(crate) async fn finish(&self, record: crate::mutation_journal::Record) -> Result<()> {
        self.verify()?;
        let config = Arc::clone(&self.config);
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                journal::finish(&tx, &config, &record)?;
                budget::revision(&tx)?;
                tx.commit().map_err(|_| storage_error())
            })
            .await
    }
}

fn verify_sample_entries(path: &Path, pinned: &[File; 3]) -> Result<()> {
    for (name, file) in SAMPLE_ENTRIES.into_iter().zip(pinned) {
        let named = std::fs::symlink_metadata(sample_entry(path, name)).map_err(|_| invalid())?;
        let expected = file.metadata().map_err(|_| invalid())?;
        if named.file_type().is_symlink()
            || (named.dev(), named.ino()) != (expected.dev(), expected.ino())
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn sample_entry(path: &Path, name: &str) -> PathBuf {
    if name.is_empty() {
        path.to_path_buf()
    } else {
        path.join(name)
    }
}

#[path = "mutation_ledger/probe.rs"]
mod probe;
pub(crate) use probe::run as probe;

fn invalid() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_invalid",
        "runtime mutation ledger validation failed",
    )
}

fn storage_error() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_storage_hold",
        "runtime mutation ledger storage requires verification",
    )
}

#[cfg(test)]
impl Ledger {
    pub(crate) async fn open_historical_fixture(
        path: PathBuf,
        config: RuntimeConfig,
        create: bool,
        pages: u32,
    ) -> Result<Self> {
        if create {
            return Self::create_historical_sample(path, config, pages).await;
        }
        let expected = config.clone();
        let storage = Storage::open(path.clone(), false, pages)
            .await?
            .validate(move |db| schema::open_historical_fixture(db, &expected, false))
            .await?;
        Ok(Self {
            storage,
            directory: path,
            config: Arc::new(config),
            guard: None,
        })
    }

    pub(crate) async fn open_fault_vfs(
        path: PathBuf,
        config: RuntimeConfig,
        name: String,
    ) -> Result<Self> {
        let storage = Storage::open_fault_vfs(path.clone(), false, 32_768, name).await?;
        let expected = config.clone();
        let storage = storage
            .validate(move |db| schema::open(db, &expected, false))
            .await?;
        Ok(Self {
            storage,
            config: Arc::new(config),
            directory: path,
            guard: None,
        })
    }

    pub(crate) async fn test_record(
        &self,
        operation: Operation,
    ) -> Result<crate::mutation_journal::Record> {
        let config = Arc::clone(&self.config);
        self.storage
            .call(move |db| {
                journal::load(db, &config, &operation)?
                    .and_then(|stored| stored.record)
                    .ok_or_else(invalid)
            })
            .await
    }
}

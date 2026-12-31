//! Exact retained bytes and indexed permanent replay refusal. Active-ledger
//! deactivation is a separate, ordered step after this archive has committed.
mod collection;
mod collection_artifacts;
pub(crate) mod collection_probe;
pub(crate) use cma_runtime_wire::runtime_ledger_collection_artifact::LedgerCollectionArtifactReferenceV1 as CollectionReference;
mod collection_completion;
mod collection_receipt;
mod collection_reference;
pub(crate) use collection_receipt::CollectionCompletion;
mod collection_transition;
pub(crate) use collection_transition::complete_collection_held;
mod collection_storage_probe;
mod probe;
mod probe_sources;
mod transfer;
pub(crate) use transfer::Direction;
mod indexed;
pub(crate) use indexed::{BoundedReceiptReference, PreparedBoundedReceipt};
mod indexed_deactivation;
pub(crate) use indexed_deactivation::{deactivate_collected_held, deactivate_held};
mod record;
mod schema;
#[cfg(test)]
mod tests;
mod verification;
pub(crate) use probe::run as probe;

pub(crate) use record::{group_key, SourceRecord};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::ledger_storage::Storage;
use crate::mutation_journal::Operation;
use crate::mutation_ledger::{Mutation, MutationScope};
use cma_runtime::enforcement::exact_bytes;
use cma_runtime::ledger_archive_rules::{
    archive_payload_bytes, archive_record_ordered, archive_signed_bytes, stored_archive_receipt,
    ArchiveReceiptBinding, ArchiveRecordOrder, StoredArchiveReceipt,
};
use cma_runtime::retirement_rules::{transfer_version_allowed, valid_transfer_proof};
use cma_runtime_wire::runtime_ledger_retirement::{
    ledger_retired_agent_key, ledger_retired_worktree_key,
};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) struct Archive {
    storage: Storage,
    config: Arc<RuntimeConfig>,
    path: PathBuf,
    identity: [(u64, u64); 3],
    anchor: Option<Arc<std::fs::File>>,
    version: Version,
    archive_id: String,
}

pub(crate) use cma_runtime::retirement_rules::Version;

/// Only a complete source selection and authoritative settled-deletion proof
/// may construct this input. A source digest alone does not grant retirement.
#[derive(Clone)]
pub(crate) struct GroupProof {
    pub(crate) key: String,
    pub(crate) source_sha256: String,
    pub(crate) observation_sha256: String,
    pub(crate) records: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub(crate) records: u64,
    pub(crate) bytes: u64,
    pub(crate) complete: bool,
}

impl Archive {
    pub(crate) async fn open(
        path: PathBuf,
        config: RuntimeConfig,
        archive_id: String,
        create: bool,
        pages: u32,
    ) -> Result<Self> {
        Self::open_version(path, config, archive_id, create, pages, Version::Legacy).await
    }

    pub(crate) async fn open_version(
        path: PathBuf,
        config: RuntimeConfig,
        archive_id: String,
        create: bool,
        pages: u32,
        version: Version,
    ) -> Result<Self> {
        let storage = Storage::open(path.clone(), create, pages).await?;
        let expected = config.clone();
        let retained_id = archive_id.clone();
        let storage = storage
            .validate(move |db| schema::open(db, &expected, &archive_id, create, version))
            .await?;
        let identity = match identity(&path) {
            Ok(identity) => identity,
            Err(error) => {
                storage.close().await?;
                return Err(error);
            }
        };
        Ok(Self {
            storage,
            config: Arc::new(config),
            path,
            identity,
            anchor: None,
            version,
            archive_id: retained_id,
        })
    }

    pub(crate) async fn create_anchored(
        directory: Arc<std::fs::File>,
        config: RuntimeConfig,
        archive_id: String,
        pages: u32,
    ) -> Result<Self> {
        let storage = Storage::open_anchored(Arc::clone(&directory), pages).await?;
        let expected = config.clone();
        let retained_id = archive_id.clone();
        let storage = storage
            .validate(move |db| schema::open(db, &expected, &archive_id, true, Version::Legacy))
            .await?;
        Ok(Self {
            storage,
            config: Arc::new(config),
            path: PathBuf::new(),
            identity: [(0, 0); 3],
            anchor: Some(directory),
            version: Version::Legacy,
            archive_id: retained_id,
        })
    }

    pub(crate) fn verify(&self) -> Result<()> {
        // An anchored artifact stays confined to its original owned directory
        // even if another actor replaces its visible pathname. The publisher
        // separately verifies that pathname before it can report a ready copy.
        if self.anchor.is_none() && identity(&self.path)? != self.identity {
            return Err(invalid());
        }
        Ok(())
    }

    /// Serving cannot recover active sources while a deactivation is pending.
    /// The bounded partial index makes this independent of archive history size.
    pub(crate) async fn require_ready(&self) -> Result<()> {
        self.verify()?;
        if self.version == Version::Bounded {
            return Err(invalid());
        }
        require_reserve(&self.path, self.anchor.as_deref())?;
        let version = self.version;
        self.storage
            .call(move |db| {
                let pending: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM retired_groups WHERE complete=0)",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|_| storage_error())?;
                if pending || (version == Version::Collection && collection::pending(db)?) {
                    return Err(invalid());
                }
                Ok(())
            })
            .await
    }

    /// Check the entire prepared pair before its first active-ledger write.
    /// Both pending deactivation and completed groups permanently refuse.
    pub(crate) async fn authorize(&self, operations: &[Operation]) -> Result<()> {
        self.verify()?;
        if self.version == Version::Bounded {
            return Err(invalid());
        }
        require_reserve(&self.path, self.anchor.as_deref())?;
        if operations.is_empty() || operations.len() > 2 {
            return Err(invalid());
        }
        let mut identities = Vec::with_capacity(operations.len());
        for operation in operations {
            crate::mutation_journal::validate_operation(&self.config, operation)
                .map_err(|_| invalid())?;
            identities.push((
                group_key(operation),
                crate::mutation_scope::generation(&self.config, &operation.subject).unwrap_or(0),
                operation.operation_id.clone(),
            ));
        }
        self.storage.call(move |db| {
            for (group, scope, operation) in identities {
                let retired: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM retired_groups WHERE group_key=?) OR EXISTS(SELECT 1 FROM retired_operations WHERE scope=? AND operation_id=?)",
                    params![group, scope.to_be_bytes().as_slice(), operation],
                    |row| row.get(0),
                ).map_err(|_| storage_error())?;
                if retired {
                    return Err(RuntimeError::rejected(
                        "mutation_resource_retired",
                        "runtime mutation resource or operation has been permanently retired",
                    ));
                }
            }
            Ok(())
        }).await
    }

    pub(crate) async fn mutation_is_retired(&self, mutation: &Mutation) -> Result<bool> {
        let (agent, worktree) = match &mutation.scope {
            MutationScope::AgentSlot { slot, .. } => (
                Some(ledger_retired_agent_key(slot)),
                mutation
                    .historical_workspace
                    .as_deref()
                    .zip(mutation.historical_worktree.as_deref())
                    .map(|(workspace, worktree)| ledger_retired_worktree_key(workspace, worktree)),
            ),
            MutationScope::Workspace { .. }
            | MutationScope::Sandbox
            | MutationScope::Credential => (None, None),
        };
        // The retained operation index uses scope zero for home effects and the
        // runtime generation for historical process effects.
        let generation = self.config.generation.to_be_bytes();
        let operation = mutation.rt_op_id.clone();
        self.storage
            .call(move |db| {
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM retired_groups WHERE group_key IN (?1, ?2))
                         OR EXISTS(SELECT 1 FROM retired_operations
                                   WHERE scope IN (zeroblob(8), ?3) AND operation_id=?4)",
                    params![agent, worktree, generation.as_slice(), operation],
                    |row| row.get(0),
                )
                .map_err(|_| storage_error())
            })
            .await
    }

    /// Copy one group a record at a time within one archive transaction. The
    /// caller keeps its writer exclusion throughout selection and deactivation.
    /// A cancelled reply never authorizes deleting source bytes on assumption.
    // formal: core — Check the bound group and ordered observations and publish only a matching retained receipt. | ledger_archive_rules::stored_archive_receipt
    pub(crate) async fn prepare(
        &self,
        proof: GroupProof,
        mut read: impl FnMut(u32) -> Result<SourceRecord> + Send + 'static,
    ) -> Result<Receipt> {
        self.verify()?;
        if !transfer_version_allowed(self.version)
            || !valid_transfer_proof(
                proof.key.as_bytes(),
                proof.source_sha256.as_bytes(),
                proof.observation_sha256.as_bytes(),
                proof.records,
            )
        {
            return Err(invalid());
        }
        let config = Arc::clone(&self.config);
        let directory = self.path.clone();
        let anchor = self.anchor.clone();
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                if let Some(receipt) = existing(&tx, &proof)? {
                    verification::group(&tx, &config, &proof, &receipt)?;
                    return Ok(receipt);
                }
                require_reserve(&directory, anchor.as_deref())?;
                tx.execute(
                    "INSERT INTO retired_groups VALUES (?,?,?,?,1,0)",
                    params![
                        proof.key,
                        proof.source_sha256,
                        proof.observation_sha256,
                        proof.records
                    ],
                )
                .map_err(|_| storage_error())?;
                let mut source_digest = Sha256::new();
                let mut bytes = 0_u64;
                let mut previous: Option<(u64, u8, String)> = None;
                for index in 0..proof.records {
                    let record = read(index)?;
                    let order = ArchiveRecordOrder {
                        scope: record.scope,
                        kind: record.kind,
                        name: record.name.as_bytes(),
                    };
                    let last = previous.as_ref().map(|(scope, kind, name)| ArchiveRecordOrder {
                        scope: *scope,
                        kind: *kind,
                        name: name.as_bytes(),
                    });
                    if !archive_record_ordered(last, order) {
                        return Err(invalid());
                    }
                    previous = Some((record.scope, record.kind, record.name.clone()));
                    let operation = record.operation(&config)?;
                    if !exact_bytes(group_key(&operation).as_bytes(), proof.key.as_bytes()) {
                        return Err(invalid());
                    }
                    record.hash_into(&mut source_digest);
                    bytes = archive_payload_bytes(bytes, record.bytes.len() as u64)
                        .ok_or_else(invalid)?;
                    let payload_hash = format!("{:x}", Sha256::digest(&record.bytes));
                    tx.execute(
                        "INSERT INTO archived_records VALUES (?,?,?,?,?,?)",
                        params![
                            proof.key,
                            record.scope.to_be_bytes().as_slice(),
                            record.kind,
                            record.name,
                            payload_hash,
                            record.bytes
                        ],
                    )
                    .map_err(|_| storage_error())?;
                    tx.execute(
                        "INSERT INTO retired_operations VALUES (?,?,?) ON CONFLICT DO NOTHING",
                        params![
                            record.scope.to_be_bytes().as_slice(),
                            operation.operation_id,
                            proof.key
                        ],
                    )
                    .map_err(|_| storage_error())?;
                    let owner: String = tx.query_row(
                    "SELECT group_key FROM retired_operations WHERE scope=? AND operation_id=?",
                    params![record.scope.to_be_bytes().as_slice(), operation.operation_id],
                    |row| row.get(0),
                ).map_err(|_| storage_error())?;
                    if !exact_bytes(owner.as_bytes(), proof.key.as_bytes()) {
                        return Err(invalid());
                    }
                }
                let source = format!("{:x}", source_digest.finalize());
                if !exact_bytes(source.as_bytes(), proof.source_sha256.as_bytes()) {
                    return Err(invalid());
                }
                let signed_bytes = archive_signed_bytes(bytes).ok_or_else(invalid)?;
                tx.execute(
                    "UPDATE retired_groups SET bytes=? WHERE group_key=?",
                    params![signed_bytes, proof.key],
                )
                .map_err(|_| storage_error())?;
                tx.commit().map_err(|_| storage_error())?;
                let receipt = existing(db, &proof)?.ok_or_else(invalid)?;
                verification::group(db, &config, &proof, &receipt)?;
                Ok(receipt)
            })
            .await
    }

    /// Fixture-only completion. Production transitions use transfer_group.
    #[cfg(test)]
    pub(crate) async fn complete(&self, key: String, source_sha256: String) -> Result<()> {
        self.verify()?;
        if !record::digest(&key) || !record::digest(&source_sha256) {
            return Err(invalid());
        }
        let config = Arc::clone(&self.config);
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                let (observation_sha256, records): (String, u32) = tx.query_row(
                    "SELECT observation_sha256,records FROM retired_groups WHERE group_key=? AND source_sha256=?",
                    params![key, source_sha256], |row| Ok((row.get(0)?, row.get(1)?)),
                ).map_err(|_| invalid())?;
                if !record::digest(&observation_sha256) || records == 0 || records > 65_536 {
                    return Err(invalid());
                }
                let proof = GroupProof { key, source_sha256, observation_sha256, records };
                let receipt = existing(&tx, &proof)?.ok_or_else(invalid)?;
                verification::group(&tx, &config, &proof, &receipt)?;
                let changed = tx.execute(
                "UPDATE retired_groups SET complete=1 WHERE group_key=? AND source_sha256=?",
                params![proof.key, proof.source_sha256],
            ).map_err(|_| storage_error())?;
                if changed != 1 {
                    return Err(invalid());
                }
                tx.commit().map_err(|_| storage_error())
            })
            .await
    }

    pub(crate) async fn close(self) -> Result<()> {
        self.storage.close().await
    }
}

// formal: core — Return the retained SQLite receipt only when its source, observation, count and byte observations match. | ledger_archive_rules::stored_archive_receipt
fn existing(db: &rusqlite::Connection, proof: &GroupProof) -> Result<Option<Receipt>> {
    type Existing = (String, String, i64, i64, bool);
    let existing: Option<Existing> = db.query_row(
        "SELECT source_sha256,observation_sha256,records,bytes,complete FROM retired_groups WHERE group_key=?",
        [&proof.key],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((source, observation, records, bytes, complete)) = existing else {
        return Ok(None);
    };
    let expected = ArchiveReceiptBinding {
        source: proof.source_sha256.as_bytes(),
        observation: proof.observation_sha256.as_bytes(),
        records: proof.records,
    };
    let stored = StoredArchiveReceipt {
        source: source.as_bytes(),
        observation: observation.as_bytes(),
        records,
        bytes,
        complete,
    };
    let (records, bytes, complete) = stored_archive_receipt(expected, stored).ok_or_else(invalid)?;
    Ok(Some(Receipt {
        records,
        bytes,
        complete,
    }))
}

fn require_reserve(path: &Path, anchor: Option<&std::fs::File>) -> Result<()> {
    match anchor {
        Some(anchor) => crate::ledger_storage::anchored::require(anchor),
        None => crate::ledger_storage::reserve::require(path),
    }
}

fn identity(path: &Path) -> Result<[(u64, u64); 3]> {
    use std::os::unix::fs::MetadataExt;
    for ancestor in path.ancestors() {
        if !std::fs::symlink_metadata(ancestor)
            .map_err(|_| invalid())?
            .is_dir()
        {
            return Err(invalid());
        }
    }
    let paths = [
        path.to_owned(),
        path.join("ledger.sqlite3"),
        path.join("writer.lock"),
    ];
    let mut result = [(0, 0); 3];
    for (index, path) in paths.iter().enumerate() {
        let metadata = std::fs::symlink_metadata(path).map_err(|_| invalid())?;
        if (index == 0 && !metadata.is_dir())
            || (index != 0 && (!metadata.is_file() || metadata.nlink() != 1))
            || metadata.mode() & 0o077 != 0
            || metadata.uid() != unsafe { libc::geteuid() }
        {
            return Err(invalid());
        }
        result[index] = (metadata.dev(), metadata.ino());
    }
    Ok(result)
}

fn invalid() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_retirement_archive_invalid",
        "runtime retirement archive requires verification",
    )
}

fn storage_error() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_storage_hold",
        "runtime mutation ledger storage requires verification",
    )
}

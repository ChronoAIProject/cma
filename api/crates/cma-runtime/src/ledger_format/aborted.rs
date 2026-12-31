//! Discard only an initial store which never reached its published database path.
//! A missing manifest over a final database is ambiguous and remains held.
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use cma_runtime::ledger_aborted::{
    abandoned_stamp, conversion_stage_entry, reserve_prefix_fits, unpublished_barrier,
    unpublished_database, unpublished_file, unpublished_inventory_matches,
    unpublished_removal_order, unpublished_stage, Stamp, UnpublishedBarrier, UnpublishedDatabase,
};
use cma_runtime::ledger_descriptor::{descriptor_install_parts, descriptor_marker_parts};
use cma_runtime::ledger_publication::{
    observed_publication_entry, publication_entry, PublicationEntry,
};

use super::{
    descriptor::Descriptor, hold_at, io, publication, BARRIER, DATABASE, LOCK, MANIFEST, STAGE,
    TEMP,
};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::mutation_ledger::Ledger;

type Inventory = BTreeMap<PathBuf, Stamp>;

// formal: no decision — Observe the original ordered paths and stamps for the inventory comparison.
fn inventory_entries(
    inventory: &Inventory,
) -> Vec<(Vec<cma_runtime::filesystem_rules::PathPart<'_>>, &Stamp)> {
    inventory
        .iter()
        .map(|(path, stamp)| (crate::paths::path_parts(path), stamp))
        .collect()
}

/// A stage without a published intent has never supplied serving authority.
/// Only the publisher holding the same retained source and outer lock may retry.
// formal: core — Check private staging identities again before deleting the unused conversion stage. | ledger_aborted::unpublished_inventory_matches
pub(super) fn discard_conversion_stage(stage: &Path) -> Result<()> {
    let PublicationEntry::Existing(stage) = observed_publication_entry(io::exists(stage)?, stage)
    else {
        return Ok(());
    };
    let mut contents = Inventory::new();
    let names = [
        "writer.lock",
        "ledger.sqlite3",
        "ledger.sqlite3-journal",
        "emergency.reserve",
    ];
    entries(stage, &names, &mut contents)?;
    let lock_path = stage.join("writer.lock");
    let _writer = if contents.contains_key(&lock_path) {
        let file = private_file(&lock_path, 0)?;
        file.try_lock()
            .map_err(|_| hold_at("conversion.stage_writer_held"))?;
        Some(file)
    } else {
        None
    };
    let stage_parts = crate::paths::path_parts(stage);
    for (path, identity) in &contents {
        if !conversion_stage_entry(identity, &crate::paths::path_parts(path), &stage_parts) {
            return Err(hold_at("conversion.stage_identity"));
        }
    }
    let mut current = Inventory::new();
    entries(stage, &names, &mut current)?;
    if !unpublished_inventory_matches(&inventory_entries(&current), &inventory_entries(&contents)) {
        return Err(hold_at("conversion.stage_identity"));
    }
    crate::fs_durability::remove_dir_all(stage)
        .map_err(|error| io_failure("remove_stage_and_sync", "conversion.stage_cleanup", error))
}

// formal: core — Verify the entry name against the exact original inventory allowlist. | ledger_publication::publication_entry
fn entries(path: &Path, allowed: &[&str], inventory: &mut Inventory) -> Result<()> {
    if !io::exists(path)? {
        return Ok(());
    }
    io::directories(path)?;
    stamp(path, inventory)?;
    for entry in std::fs::read_dir(path)
        .map_err(|error| io_failure("read_directory", "recovery.inventory", error))?
    {
        let entry =
            entry.map_err(|error| io_failure("read_directory", "recovery.inventory", error))?;
        if !publication_entry(entry.file_name().as_encoded_bytes(), allowed) {
            return Err(hold_at("recovery.unknown_state"));
        }
        stamp(&entry.path(), inventory)?;
    }
    Ok(())
}

// formal: core — Bind the observed inode, mode and size to the entry after validating its original type and owner. | ledger_aborted::abandoned_stamp
fn stamp(path: &Path, inventory: &mut Inventory) -> Result<()> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| io_failure("inspect_metadata", "recovery.metadata", error))?;
    let stamp = abandoned_stamp(
        metadata.is_dir(),
        metadata.is_file(),
        metadata.nlink(),
        metadata.uid(),
        unsafe { libc::geteuid() },
        metadata.dev(),
        metadata.ino(),
        metadata.mode(),
        metadata.len(),
    )
    .ok_or_else(|| metadata_failure("recovery.path_shape", &metadata, None))?;
    inventory.insert(path.to_owned(), stamp);
    Ok(())
}

// formal: core — Refuse published state first, then inventory the original retained roots and staged files. | ledger_publication::observed_publication_entry
fn inventory(config: &RuntimeConfig) -> Result<Inventory> {
    // A transport acknowledgement is not the serving commit. Final DB, manifest,
    // durable intent, installation, retirement and unknown authority all exclude
    // this path, even when the database happens to have no application rows.
    for name in [publication::INTENT, MANIFEST, DATABASE, TEMP] {
        let path = config.state_root.join(name);
        if matches!(
            observed_publication_entry(io::exists(&path)?, path),
            PublicationEntry::Existing(_)
        ) {
            return Err(hold_at("recovery.published_or_intent_state"));
        }
    }
    crate::persistent_home::verify_initial(config)?;
    crate::retirement_format::require_absent(config)?;
    super::retained_transfer(config)?;
    let mut result = Inventory::new();
    entries(
        &config.state_root,
        &[
            "home-binding",
            "workspace-removal-writer-v1.lock",
            "workspace-removal-writer-v1.json",
            LOCK,
            STAGE,
            "mutation-authority",
            "runtime-mutations",
            "process-generation-1",
        ],
        &mut result,
    )?;
    entries(
        &config.state_root.join("home-binding"),
        &["binding.json"],
        &mut result,
    )?;
    entries(
        &config.state_root.join("process-generation-1"),
        &["mutation-authority", "runtime-mutations"],
        &mut result,
    )?;
    entries(&config.checkpoint_root, &["runtime-state"], &mut result)?;
    for path in marker_paths(config) {
        entries(
            path.parent()
                .ok_or_else(|| hold_at("recovery.marker_parent"))?,
            &[BARRIER],
            &mut result,
        )?;
    }
    entries(
        &config.state_root.join(STAGE),
        &["writer.lock", "ledger.sqlite3", "emergency.reserve"],
        &mut result,
    )?;
    Ok(result)
}

// formal: core — Assemble the original transfer, base and generation marker paths in order. | ledger_descriptor::descriptor_marker_parts
fn marker_paths(config: &RuntimeConfig) -> [PathBuf; 5] {
    let (transfer_scope, transfer_barrier) = descriptor_install_parts();
    let (generation, [authority, mutations], barrier) = descriptor_marker_parts(1);
    let root = &config.state_root;
    let generation = root.join(format!("process-generation-{generation}"));
    [
        config
            .checkpoint_root
            .join(transfer_scope)
            .join(transfer_barrier),
        root.join(authority).join(barrier),
        root.join(mutations).join(barrier),
        generation.join(authority).join(barrier),
        generation.join(mutations).join(barrier),
    ]
}

// formal: core — Require the original metadata constraints before returning the opened file. | ledger_aborted::unpublished_file
fn private_file(path: &Path, bound: u64) -> Result<File> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| io_failure("read_existing", "recovery.file_open", error))?;
    let m = file
        .metadata()
        .map_err(|error| io_failure("inspect_metadata", "recovery.metadata", error))?;
    if !unpublished_file(
        m.is_file(),
        m.nlink(),
        m.uid(),
        unsafe { libc::geteuid() },
        m.mode(),
        m.len(),
        bound,
    ) {
        return Err(metadata_failure("recovery.private_file", &m, Some(bound)));
    }
    Ok(file)
}

// formal: core — Check the present staged directory and its original reserve prefix before accepting incomplete creation. | ledger_aborted::reserve_prefix_fits
fn incomplete(config: &RuntimeConfig) -> Result<Option<File>> {
    let stage = config.state_root.join(STAGE);
    if !io::exists(&stage)? {
        return Ok(None);
    }
    let m = std::fs::symlink_metadata(&stage)
        .map_err(|error| io_failure("inspect_metadata", "recovery.metadata", error))?;
    if !unpublished_stage(m.is_dir(), m.mode()) {
        return Err(metadata_failure("recovery.stage_mode", &m, None));
    }
    let writer = stage.join("writer.lock");
    let lock = if io::exists(&writer)? {
        let file = private_file(&writer, 0)?;
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => hold_at("recovery.writer_held"),
            std::fs::TryLockError::Error(error) => {
                io_failure("lock_existing", "recovery.writer_lock", error)
            }
        })?;
        Some(file)
    } else {
        None
    };
    let database = stage.join("ledger.sqlite3");
    if io::exists(&database)? {
        private_file(&database, 0)?;
    }
    let reserve = stage.join("emergency.reserve");
    if io::exists(&reserve)? {
        let mut file = private_file(&reserve, crate::ledger_storage::reserve::BYTES)?
            .take(crate::ledger_storage::reserve::BYTES + 1);
        let mut total = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let size = file
                .read(&mut buffer)
                .map_err(|error| io_failure("read_reserve", "recovery.reserve_read", error))?;
            if size == 0 {
                break;
            }
            total = reserve_prefix_fits(
                total,
                crate::ledger_storage::reserve::BYTES,
                &buffer[..size],
            )
            .ok_or_else(|| hold_at("recovery.reserve_content"))?;
        }
    }
    Ok(lock)
}

/// Caller holds both the supervisor construction lock and the existing format lock.
// formal: core — Select the original inspection and revalidate the unchanged inventory before each ordered removal. | ledger_aborted::unpublished_removal_order
pub(super) fn discard(config: &RuntimeConfig) -> Result<()> {
    let mut snapshot = inventory(config)?;
    let stage = config.state_root.join(STAGE);
    let database = stage.join("ledger.sqlite3");
    let mut descriptor = None;
    let (proof, _incomplete_writer) = match unpublished_database(snapshot.get(&database), &stage) {
        UnpublishedDatabase::InspectClosed(stage) => (
            Some(
                crate::ledger_storage::inspect_closed(stage, |db| {
                    let store: Vec<u8> = db
                        .query_row(
                            "SELECT store_id FROM metadata WHERE singleton=1",
                            [],
                            |row| row.get(0),
                        )
                        .map_err(|_| hold_at("recovery.store_identity"))?;
                    let store = uuid::Uuid::from_slice(&store)
                        .map_err(|_| hold_at("recovery.store_identity"))?
                        .to_string();
                    Ledger::verify_fresh_publication(db, config, &store)?;
                    descriptor = Some(Descriptor::new(config, store)?);
                    Ok(())
                })
                .map_err(|_| hold_at("recovery.nonfresh_database"))?,
            ),
            None,
        ),
        UnpublishedDatabase::InspectIncomplete => (None, incomplete(config)?),
    };
    for path in marker_paths(config) {
        match unpublished_barrier(io::exists(&path)?, path, descriptor.as_ref()) {
            UnpublishedBarrier::Absent => {}
            UnpublishedBarrier::Verify(path, expected) => expected.verify([path])?,
            UnpublishedBarrier::Hold => return Err(hold_at("recovery.barrier_without_store")),
        }
    }
    if let Some(proof) = &proof {
        proof.verify_at(&stage)?;
    }
    #[cfg(test)]
    super::tests::replace_aborted_path(config);
    // Delete barriers before the unused DB. After DB deletion every remaining
    // file is a recognizable empty creation prefix, so another interruption can
    // restart this same bounded cleanup without an absence-based DB proof.
    let paths = unpublished_removal_order(
        marker_paths(config),
        database,
        stage.join("emergency.reserve"),
        stage.join("writer.lock"),
    );
    for (index, path) in paths.into_iter().enumerate() {
        let _ = index;
        if snapshot.contains_key(&path) {
            if !unpublished_inventory_matches(
                &inventory_entries(&inventory(config)?),
                &inventory_entries(&snapshot),
            ) {
                return Err(hold_at("recovery.path_replaced"));
            }
            crate::fs_durability::remove_file(&path).map_err(|error| {
                io_failure("remove_file_and_sync", "recovery.remove_file", error)
            })?;
            snapshot.remove(&path);
            #[cfg(test)]
            super::tests::checkpoint(&config.state_root, &format!("discard-{index}"))?;
        }
    }
    if snapshot.contains_key(&stage) {
        if !unpublished_inventory_matches(
            &inventory_entries(&inventory(config)?),
            &inventory_entries(&snapshot),
        ) {
            return Err(hold_at("recovery.path_replaced"));
        }
        crate::fs_durability::remove_dir(&stage).map_err(|error| {
            io_failure("remove_directory_and_sync", "recovery.remove_stage", error)
        })?;
        #[cfg(test)]
        super::tests::checkpoint(&config.state_root, "discard-stage")?;
    }
    // Keep the stable outer lock inode held until the replacement is open.
    tracing::warn!(
        predicate = "recovery.unpublished_initial_store",
        "discarded unused initial ledger publication"
    );
    Ok(())
}

// formal: no decision — Log the observed syscall fields and return the existing format hold.
fn io_failure(
    operation: &'static str,
    predicate: &'static str,
    error: std::io::Error,
) -> crate::failure::RuntimeError {
    tracing::error!(predicate, operation, object_role = "initial_publication", error_kind = ?error.kind(), raw_errno = error.raw_os_error(),
        "runtime mutation ledger format requires verification");
    super::hold()
}

// formal: no decision — Log the observed metadata and original bound and return the existing format hold.
fn metadata_failure(
    predicate: &'static str,
    metadata: &std::fs::Metadata,
    bound: Option<u64>,
) -> crate::failure::RuntimeError {
    tracing::error!(
        predicate,
        operation = "inspect_existing",
        object_role = "initial_publication",
        observed_mode = metadata.mode() & 0o7777,
        observed_size = metadata.len(),
        maximum_size = bound.unwrap_or(u64::MAX),
        size_valid = bound.is_none_or(|limit| metadata.len() <= limit),
        required_group_other_mask = 0u32,
        regular_file = metadata.is_file(),
        directory = metadata.is_dir(),
        single_link = metadata.nlink() == 1,
        effective_owner = metadata.uid() == unsafe { libc::geteuid() },
        private_mode = metadata.mode() & 0o077 == 0,
        "runtime mutation ledger format requires verification"
    );
    super::hold()
}

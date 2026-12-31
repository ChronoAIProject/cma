//! Bounded, non-evicting preservation outside skill discovery on the same home.
use super::{conflict, io};
use crate::failure::{Result, RuntimeError};
use crate::agent_skill_install::file_fault;
use cma_runtime::skill_destination::stage_root_ready;
use cma_runtime::skill_exchange::{skip_current, sync_evidence_parent};
use cma_runtime::skill_limits::{
    retention_capacity, retention_charge, retention_entry, retention_node, retention_slot,
    retention_sum,
};
use std::path::Path;

fn full() -> RuntimeError {
    RuntimeError::rejected(
        "agent_skill_upgrade_retention_full",
        "Retained skill trees reached 32 entries or 512 MiB; archive and remove settled trees from the Agent home's .cma-skill-upgrades directory before a new attempt. Never remove pending operation evidence.",
    )
}

// formal: core — Reopen the real retention directory after syncing only a fresh creation. | skill_exchange::sync_evidence_parent
pub(super) fn prepare(stage: &Path) -> Result<()> {
    let parent = stage.parent().expect("retention parent");
    let creation = std::fs::create_dir(parent);
    let failure = creation.as_ref().err().map(file_fault);
    if !stage_root_ready(failure) {
        creation.map_err(io)?;
    }
    if sync_evidence_parent(failure) {
        crate::fs_durability::sync_parent(parent).map_err(io)?;
    }
    if !crate::paths::path_is_directory(parent) {
        return Err(conflict("skill retention parent is not a real directory"));
    }
    Ok(())
}

// formal: core — Iterate sibling paths, excluding the current stage by Path identity, and apply the verified receipt and tree budgets. | skill_limits::retention_slot
pub(super) fn reserve(stage: &Path, incoming: u64) -> Result<()> {
    let parent = stage.parent().expect("retention parent");
    let mut count = 0usize;
    // Include the installation receipt in each retained tree's size budget.
    let mut total = retention_charge(incoming);
    let current = crate::paths::path_parts(stage);
    for entry in std::fs::read_dir(parent).map_err(io)? {
        let path = entry.map_err(io)?.path();
        if skip_current(&crate::paths::path_parts(&path), &current) {
            continue;
        }
        count = retention_slot(count).ok_or_else(full)?;
        let mut entries = 0;
        measure(&path, &mut total, &mut entries, 0)?;
    }
    if !retention_capacity(total) {
        return Err(full());
    }
    Ok(())
}

// formal: core — Charge one observation per visited path, then traverse directories or add regular file sizes without following links. | skill_limits::retention_node
fn measure(path: &Path, total: &mut u64, entries: &mut usize, depth: usize) -> Result<()> {
    *entries = retention_node(*entries, depth).ok_or_else(full)?;
    let metadata = std::fs::symlink_metadata(path).map_err(io)?;
    match retention_entry(metadata.is_dir(), metadata.is_file(), metadata.is_symlink()) {
        Some(true) => {
            for entry in std::fs::read_dir(path).map_err(io)? {
                measure(&entry.map_err(io)?.path(), total, entries, depth + 1)?;
            }
        }
        Some(false) => *total = retention_sum(*total, metadata.len()).ok_or_else(full)?,
        None => {
            return Err(conflict(
                "retained skill tree contains a link or special entry",
            ));
        }
    }
    Ok(())
}

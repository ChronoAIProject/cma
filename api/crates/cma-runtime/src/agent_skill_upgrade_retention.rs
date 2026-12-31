//! Bounded, non-evicting preservation outside skill discovery on the same home.
use super::{conflict, io};
use crate::failure::{Result, RuntimeError};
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

pub(super) fn prepare(stage: &Path) -> Result<()> {
    let parent = stage.parent().expect("retention parent");
    match std::fs::create_dir(parent) {
        Ok(()) => crate::fs_durability::sync_parent(parent).map_err(io)?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io(e)),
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
    for entry in std::fs::read_dir(parent).map_err(io)? {
        let path = entry.map_err(io)?.path();
        if path == stage {
            continue;
        }
        if !retention_slot(count) {
            return Err(full());
        }
        count += 1;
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

//! Directory custody for Skill preparation, publication and cleanup.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_device_rule(source, destination, result)))]
pub fn same_device(source: u64, destination: u64) -> bool {
    source == destination
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures volume_directory_rule(root_dir, entry_dir, root_dev, entry_dev, result)))]
pub fn volume_directory(root_dir: bool, entry_dir: bool, root_dev: u64, entry_dev: u64) -> bool {
    root_dir && entry_dir && root_dev == entry_dev
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_inode_rule(saved, current, result)))]
pub fn recorded_inode(saved: u64, current: u64) -> bool {
    saved == current
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_directory_rule(current, held, result)))]
pub fn held_directory(current: (u64, u64), held: (u64, u64)) -> bool {
    current.0 == held.0 && current.1 == held.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolation_intact_rule(observed, original, result)))]
pub fn isolation_intact(observed: Option<(u64, u64)>, original: (u64, u64)) -> bool {
    match observed {
        Some(identity) => identity.0 == original.0 && identity.1 == original.1,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_displacement_rule(record, result)))]
pub fn pending_displacement(
    record: Option<(bool, Option<(u64, u64)>)>,
) -> (bool, Option<(u64, u64)>) {
    match record {
        Some((true, _)) => (true, None),
        Some((false, displaced)) => (true, displaced),
        None => (false, None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exchange_owned_rule(observation, result)))]
pub fn exchange_owned(observation: Option<(u64, u64)>) -> bool {
    match observation {
        Some((saved, current)) => saved == current,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures state_volume_rule(entry, result)))]
pub fn state_volume(entry: &str) -> bool {
    entry == "extract"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_name_rule(saved, requested, result)))]
pub fn allocation_name(saved: &str, requested: &str) -> bool {
    saved == requested
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures vacant_directory_rule(entries, result)))]
pub fn vacant_directory(entries: usize) -> bool {
    entries == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_record_rule(regular, links, length, result)))]
pub fn stage_record(regular: bool, links: u64, length: u64) -> bool {
    regular && links == 1 && length <= 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_file_rule(regular, links, length, result)))]
pub fn receipt_file(regular: bool, links: u64, length: u64) -> bool {
    regular && links == 1 && length <= 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_read_rule(length, result)))]
pub fn receipt_read(length: usize) -> bool {
    length <= 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_entry_rule(code, result)))]
pub fn missing_entry(code: &str) -> bool {
    code == "file_not_found"
}

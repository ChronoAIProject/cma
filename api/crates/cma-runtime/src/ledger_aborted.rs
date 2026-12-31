//! Validate observations of unpublished retained ledger artifacts.

use crate::filesystem_rules::PathPart;
use crate::ledger_descriptor::descriptor_path_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_aborted_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub struct Stamp {
    pub device: u64,
    pub inode: u64,
    pub mode: u32,
    pub size: u64,
    pub directory: bool,
}

// Rule — Keep an owned directory or a singly-linked regular file and record its exact identity.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(verus_keep_ghost, verus_spec(stamp =>
    ensures abandoned_stamp_rule(directory, file, links, uid, owner, device, inode, mode, length, stamp),
))]
pub fn abandoned_stamp(
    directory: bool,
    file: bool,
    links: u64,
    uid: u32,
    owner: u32,
    device: u64,
    inode: u64,
    mode: u32,
    length: u64,
) -> Option<Stamp> {
    if !(directory || file && links == 1) || uid != owner {
        return None;
    }
    Some(Stamp {
        device,
        inode,
        mode,
        size: if directory { 0 } else { length },
        directory,
    })
}

// Rule — A staged file is private, singly linked, owned by this Runtime and within its own bound.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures unpublished_file_rule(file, links, uid, owner, mode, length, limit, valid),
))]
pub fn unpublished_file(
    file: bool,
    links: u64,
    uid: u32,
    owner: u32,
    mode: u32,
    length: u64,
    limit: u64,
) -> bool {
    file && links == 1 && uid == owner && mode & 0o077 == 0 && length <= limit
}

// Rule — Incomplete staging may use only an observed directory with private permissions.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == unpublished_stage_rule(directory, mode),
))]
pub fn unpublished_stage(directory: bool, mode: u32) -> bool {
    directory && mode & 0o077 == 0
}

// Rule — Check every fill byte and include the whole chunk in the exact cumulative length.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures reserve_prefix_rule(total, limit, chunk@, next),
))]
pub fn reserve_prefix_fits(total: u64, limit: u64, chunk: &[u8]) -> Option<u64> {
    let added = chunk.len() as u64;
    if total > limit || added > limit - total {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= chunk.len(),
            added as int == chunk.len(),
            total as int + added <= limit,
            forall |i: int| 0 <= i < index ==> #[trigger] chunk@[i] == 0xa5,
        decreases chunk.len() - index,
    ))]
    while index < chunk.len() {
        if chunk[index] != 0xa5 {
            return None;
        }
        index += 1;
    }
    Some(total + added)
}

// Rule — Only the private stage is a directory, and every other private entry is a file.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures conversion_stage_entry_rule(identity, path@, stage@, valid),
))]
pub fn conversion_stage_entry(
    identity: &Stamp,
    path: &[PathPart<'_>],
    stage: &[PathPart<'_>],
) -> bool {
    identity.mode & 0o077 == 0 && identity.directory == descriptor_path_matches(path, stage)
}

// Rule — A new inventory authorizes removal only when each ordered path and stamp is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures unpublished_inventory_rule(observed@, original@, same),
))]
pub fn unpublished_inventory_matches(
    observed: &[(Vec<PathPart<'_>>, &Stamp)],
    original: &[(Vec<PathPart<'_>>, &Stamp)],
) -> bool {
    if observed.len() != original.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            observed.len() == original.len(),
            forall |i: int| 0 <= i < index ==> verified_inventory_entry(
                #[trigger] observed@[i], #[trigger] original@[i],
            ),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let (path, stamp) = &observed[index];
        let (original_path, original_stamp) = &original[index];
        if !descriptor_path_matches(path.as_slice(), original_path.as_slice())
            || stamp.device != original_stamp.device
            || stamp.inode != original_stamp.inode
            || stamp.mode != original_stamp.mode
            || stamp.size != original_stamp.size
            || stamp.directory != original_stamp.directory
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnpublishedDatabase<Path> {
    InspectClosed(Path),
    InspectIncomplete,
}

// Rule — A nonempty original database requires the closed-store inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(proof =>
    ensures unpublished_database_rule(observed, stage, proof),
))]
pub fn unpublished_database<Path>(
    observed: Option<&Stamp>,
    stage: Path,
) -> UnpublishedDatabase<Path> {
    match observed {
        Some(stamp) if stamp.size != 0 => UnpublishedDatabase::InspectClosed(stage),
        _ => UnpublishedDatabase::InspectIncomplete,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnpublishedBarrier<Path, Descriptor> {
    Absent,
    Verify(Path, Descriptor),
    Hold,
}

// Rule — An existing barrier needs the descriptor from the verified original database.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures unpublished_barrier_rule(observed, path, descriptor, action),
))]
pub fn unpublished_barrier<Path, Descriptor>(
    observed: bool,
    path: Path,
    descriptor: Option<Descriptor>,
) -> UnpublishedBarrier<Path, Descriptor> {
    if !observed {
        UnpublishedBarrier::Absent
    } else if let Some(descriptor) = descriptor {
        UnpublishedBarrier::Verify(path, descriptor)
    } else {
        UnpublishedBarrier::Hold
    }
}

// Rule — Remove the original marker paths before the database, its reserve and its writer.
#[cfg_attr(verus_keep_ghost, verus_spec(paths =>
    ensures unpublished_removal_order_rule(markers, database, reserve, writer, paths),
))]
pub fn unpublished_removal_order<Path>(
    markers: [Path; 5],
    database: Path,
    reserve: Path,
    writer: Path,
) -> [Path; 8] {
    let [transfer, authority, mutations, generation_authority, generation_mutations] = markers;
    [
        transfer,
        authority,
        mutations,
        generation_authority,
        generation_mutations,
        database,
        reserve,
        writer,
    ]
}

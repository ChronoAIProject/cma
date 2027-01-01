//! Interpret the native archive directory observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("directory_observation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchivePathAnchor {
    DescriptorLink,
    NativePath,
    Unsupported,
}

#[cfg_attr(verus_keep_ghost, verus_spec(anchor => ensures archive_path_anchor_rule(target, anchor)))]
pub fn archive_path_anchor(target: &str) -> ArchivePathAnchor {
    if target == "linux" {
        ArchivePathAnchor::DescriptorLink
    } else if target == "macos" {
        ArchivePathAnchor::NativePath
    } else {
        ArchivePathAnchor::Unsupported
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures archive_native_path_end_rule(path@, end)))]
pub fn archive_native_path_end(path: &[u8]) -> Option<usize> {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < offset ==> #[trigger] path@[i] != 0,
    ))]
    for offset in 0..path.len() {
        if path[offset] == 0 {
            return Some(offset);
        }
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures archive_xattr_query_rule(capacity, query)))]
pub fn archive_xattr_query(capacity: usize) -> bool {
    capacity == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveDirectoryPart<'a> {
    Root,
    Name(&'a [u8]),
    Unsupported,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_walk_part_rule(part, result)))]
pub fn archive_walk_part(part: ArchiveDirectoryPart<'_>) -> Result<Option<&[u8]>, ()> {
    match part {
        ArchiveDirectoryPart::Root => Ok(None),
        ArchiveDirectoryPart::Name(name) => Ok(Some(name)),
        ArchiveDirectoryPart::Unsupported => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_root_part_rule(part, result)))]
pub fn archive_root_is_admitted(part: Option<ArchiveDirectoryPart<'_>>) -> bool {
    matches!(part, Some(ArchiveDirectoryPart::Root))
}

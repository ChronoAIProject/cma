//! Select checkpoint manifest entries from native filesystem observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_selection_spec.rs");

use crate::filesystem_rules::{path_components_equal, PathPart};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ENTRIES: usize = 500_000;

/// The initial home observation must name a directory rather than a symlink.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures checkpoint_root_rule(directory, symlink, allowed)))]
pub fn checkpoint_root_allowed(directory: bool, symlink: bool) -> bool {
    directory && !symlink
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointSelection {
    Skip,
    TooMany,
    Inspect,
}

/// Skip excluded trees before applying the total manifest entry limit.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures checkpoint_entry_selection_rule(
    relative, exclusions@, entries, selected
)))]
pub fn select_checkpoint_entry(
    relative: &[PathPart<'_>],
    exclusions: &[Vec<PathPart<'_>>],
    entries: usize,
) -> CheckpointSelection {
    let preparing = [PathPart::Normal(b".cma"), PathPart::Normal(b"preparing")];
    let removing = [PathPart::Normal(b".cma"), PathPart::Normal(b"removing")];
    if path_components_equal(relative, 0, &preparing, 0, 2)
        || path_components_equal(relative, 0, &removing, 0, 2)
    {
        return CheckpointSelection::Skip;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= exclusions@.len(),
            forall|i: int| 0 <= i < index ==>
                !checkpoint_path_has_prefix(relative@, (#[trigger] exclusions@[i])@),
        decreases exclusions@.len() - index,
    ))]
    while index < exclusions.len() {
        let prefix = &exclusions[index];
        if path_components_equal(relative, 0, prefix.as_slice(), 0, prefix.len()) {
            return CheckpointSelection::Skip;
        }
        index += 1;
    }
    if entries >= MAX_ENTRIES {
        CheckpointSelection::TooMany
    } else {
        CheckpointSelection::Inspect
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedCheckpointKind {
    Directory,
    File,
    Symlink,
    Unsupported,
}

/// Use the native file-type observations in the original order.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures checkpoint_observed_kind_rule(dir, file, link, kind)))]
pub fn checkpoint_observed_kind(dir: bool, file: bool, link: bool) -> ObservedCheckpointKind {
    if dir {
        ObservedCheckpointKind::Directory
    } else if file {
        ObservedCheckpointKind::File
    } else if link {
        ObservedCheckpointKind::Symlink
    } else {
        ObservedCheckpointKind::Unsupported
    }
}

/// A lexical target is contained only when the original normalized root prefixes it.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures checkpoint_target_rule(root, normalized, allowed)))]
pub fn checkpoint_target_allowed(
    root: &[PathPart<'_>],
    normalized: Option<&[PathPart<'_>]>,
) -> bool {
    match normalized {
        Some(target) => path_components_equal(target, 0, root, 0, root.len()),
        None => false,
    }
}

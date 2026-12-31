//! Authorize bounded reads and creation of retained ledger metadata.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_format_io_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FORMAT_FILE_CAPACITY: usize = 8192;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MetadataHold {
    RegularFile,
    SingleLink,
    PrivateMode,
    EffectiveOwner,
    Size,
}

// Rule — Report the first failed retained-file condition in the original order.
#[cfg_attr(verus_keep_ghost, verus_spec(refused =>
    ensures format_file_metadata_rule(file, links, mode, uid, owner, size, refused),
))]
pub fn format_file_metadata(
    file: bool,
    links: u64,
    mode: u32,
    uid: u32,
    owner: u32,
    size: u64,
) -> Option<MetadataHold> {
    if !file {
        Some(MetadataHold::RegularFile)
    } else if links != 1 {
        Some(MetadataHold::SingleLink)
    } else if mode & 0o077 != 0 {
        Some(MetadataHold::PrivateMode)
    } else if uid != owner {
        Some(MetadataHold::EffectiveOwner)
    } else if size > FORMAT_FILE_CAPACITY as u64 {
        Some(MetadataHold::Size)
    } else {
        None
    }
}

// Rule — Exactly 8 KiB may be read or written, including at the boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed == format_payload_size_rule(length),
))]
pub fn format_payload_size(length: usize) -> bool {
    length <= FORMAT_FILE_CAPACITY
}

// Rule — The writer lock contains no persisted payload.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed == writer_lock_size_rule(length),
))]
pub fn writer_lock_size(length: u64) -> bool {
    length == 0
}

// Rule — Preserve the ordered private-write diagnostic and exclusive creation mode.
#[cfg_attr(verus_keep_ghost, verus_spec(operation =>
    ensures lock_operation_rule(create, operation),
))]
pub fn lock_operation(create: bool) -> (&'static str, bool) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("exclusive_lock");
        reveal_strlit("lock_existing");
    }
    if create {
        ("exclusive_lock", true)
    } else {
        ("lock_existing", false)
    }
}

// Rule — Read one byte past the allowed capacity so a growing file cannot be silently truncated.
#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    ensures format_read_probe_rule(limit),
))]
pub fn format_read_probe() -> u64 {
    FORMAT_FILE_CAPACITY as u64 + 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FormatPathObservation {
    Found,
    NotFound,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FormatPathState {
    Present,
    Absent,
    Hold,
}

// Rule — Only an explicit NotFound is an absent retained path.
#[cfg_attr(verus_keep_ghost, verus_spec(state =>
    ensures format_path_state_rule(observation, state),
))]
pub fn format_path_state(observation: FormatPathObservation) -> FormatPathState {
    match observation {
        FormatPathObservation::Found => FormatPathState::Present,
        FormatPathObservation::NotFound => FormatPathState::Absent,
        FormatPathObservation::Failed => FormatPathState::Hold,
    }
}

// Rule — Retain the exact existing ancestor only if symlink metadata identifies a directory.
#[cfg_attr(verus_keep_ghost, verus_spec(ancestor =>
    ensures format_ancestor_rule(directory, path, ancestor),
))]
pub fn format_ancestor<Path>(directory: bool, path: Path) -> Option<Path> {
    if directory {
        Some(path)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FormatDirectoryRead<Path> {
    Absent,
    Inspect(Path),
}

// Rule — An absent directory has no entries to inspect.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures format_directory_read_rule(present, path, read),
))]
pub fn format_directory_read<Path>(present: bool, path: Path) -> FormatDirectoryRead<Path> {
    if present {
        FormatDirectoryRead::Inspect(path)
    } else {
        FormatDirectoryRead::Absent
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FormatCreation<Path> {
    Verify(Path),
    Ascend,
}

// Rule — Directory creation starts at the first existing ancestor of its original path.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures format_creation_rule(present, path, step),
))]
pub fn format_creation<Path>(present: bool, path: Path) -> FormatCreation<Path> {
    if present {
        FormatCreation::Verify(path)
    } else {
        FormatCreation::Ascend
    }
}

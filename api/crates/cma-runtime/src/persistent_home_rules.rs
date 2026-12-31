//! Decisions for reading and publishing persistent home authority.

use crate::enforcement::{bytes_at, exact_bytes, lower_hex};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("persistent_home_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HOME_BINDING_BYTES: u64 = 4096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeBindingRecord<'a> {
    pub version: u8,
    pub sandbox: &'a [u8],
    pub home: &'a [u8],
    pub generation: u64,
    pub restore: Option<(&'a [u8], bool)>,
}

// Rule — Retry publication only when the existing and intended decoded bindings are identical.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures same == home_binding_retry_rule(observed, expected),
))]
pub fn home_binding_retry(
    observed: Option<HomeBindingRecord<'_>>,
    expected: HomeBindingRecord<'_>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    observed.version == expected.version
        && observed.generation == expected.generation
        && exact_bytes(observed.sandbox, expected.sandbox)
        && exact_bytes(observed.home, expected.home)
        && match (observed.restore, expected.restore) {
            (None, None) => true,
            (Some((left, completed)), Some((right, required))) => {
                completed == required && exact_bytes(left, right)
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeBindingPublish<Path> {
    Link(Path, Path),
    Replace(Path, Path),
}

// Rule — Initial publication uses an exclusive link. Existing authority is advanced by replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures home_binding_publish_rule(initial, temporary, canonical, effect),
))]
pub fn home_binding_publish<Path>(
    initial: bool,
    temporary: Path,
    canonical: Path,
) -> HomeBindingPublish<Path> {
    if initial {
        HomeBindingPublish::Link(temporary, canonical)
    } else {
        HomeBindingPublish::Replace(temporary, canonical)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeLinkResult<Error> {
    Published,
    Exists(Error),
    Failed(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeLinkAction<Error> {
    RemoveStage,
    InspectBinding(Error),
    Refuse(Error),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures home_link_action_rule(observed, action),
))]
pub fn home_link_action<Error>(observed: HomeLinkResult<Error>) -> HomeLinkAction<Error> {
    match observed {
        HomeLinkResult::Published => HomeLinkAction::RemoveStage,
        HomeLinkResult::Exists(error) => HomeLinkAction::InspectBinding(error),
        HomeLinkResult::Failed(error) => HomeLinkAction::Refuse(error),
    }
}

// Rule — A staged binding contributes only its exact prefix of the intended payload.
#[cfg_attr(verus_keep_ghost, verus_spec(offset =>
    ensures home_binding_suffix_rule(intended@, staged@, offset),
))]
pub fn home_binding_suffix(intended: &[u8], staged: &[u8]) -> Option<usize> {
    if bytes_at(intended, staged, 0) {
        Some(staged.len())
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures home_binding_size_rule(observed, valid),
))]
pub fn home_binding_size(observed: u64) -> bool {
    observed <= HOME_BINDING_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures home_generation_rule(observed, generation, current),
))]
pub fn home_generation_matches(observed: u64, generation: u64) -> bool {
    observed == generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeTemporary {
    Canonical,
    Staged,
    InvalidEncoding,
    Unknown,
}

// Rule — Only canonical binding.json and the 32/64-digit staged names are recognized.
#[cfg_attr(verus_keep_ghost, verus_spec(entry =>
    ensures home_temporary_rule(name, entry),
))]
pub fn home_temporary_name(name: Option<&[u8]>) -> HomeTemporary {
    let Some(name) = name else {
        return HomeTemporary::InvalidEncoding;
    };
    if exact_bytes(name, b"binding.json") {
        return HomeTemporary::Canonical;
    }
    if (name.len() == 42 || name.len() == 74)
        && bytes_at(name, b".home-", 0)
        && bytes_at(name, b".tmp", name.len() - 4)
    {
        let (_, rest) = name.split_at(6);
        let (id, _) = rest.split_at(rest.len() - 4);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(rest@ =~= name@.subrange(6, name@.len() as int));
            assert(id@ =~= rest@.subrange(0, rest@.len() as int - 4));
            assert(id@ =~= name@.subrange(6, name@.len() as int - 4));
            assert(id@.len() == name@.len() - 10);
        }
        if lower_hex(id, id.len()) {
            return HomeTemporary::Staged;
        }
    }
    HomeTemporary::Unknown
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    ensures home_inventory_count_rule(index, fits),
))]
pub fn home_inventory_index_fits(index: usize) -> bool {
    index < 32
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeInitialEntry {
    Writer,
    Directory,
    Occupied,
}

// Rule — Initial inspection allows only the binding directory and the pre-publish writer lock.
#[cfg_attr(verus_keep_ghost, verus_spec(entry =>
    ensures home_initial_entry_rule(name@, entry),
))]
pub fn home_initial_entry(name: &[u8]) -> HomeInitialEntry {
    if exact_bytes(name, b"workspace-removal-writer-v1.lock") {
        HomeInitialEntry::Writer
    } else if exact_bytes(name, b"home-binding") {
        HomeInitialEntry::Directory
    } else {
        HomeInitialEntry::Occupied
    }
}

// Rule — The original binding is regular and its observed length is at most 4096.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures home_record_metadata_rule(regular, symlink, length, valid),
))]
pub fn home_record_metadata(regular: bool, symlink: bool, length: u64) -> bool {
    regular && !symlink && home_binding_size(length)
}

// Rule — Request one byte beyond the legal limit so growth cannot hide a suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    ensures home_binding_read_limit_rule(limit),
))]
pub fn home_binding_read_limit() -> u64 {
    HOME_BINDING_BYTES + 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeDirectoryObservation<Error> {
    Found { directory: bool, symlink: bool },
    Missing,
    Failed(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeDirectoryAction<Error> {
    Read,
    Absent,
    Invalid,
    Failed(Error),
}

// Rule — Only a real directory is usable, and only NotFound denotes absence.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures home_directory_rule(observed, action),
))]
pub fn home_directory<Error>(
    observed: HomeDirectoryObservation<Error>,
) -> HomeDirectoryAction<Error> {
    match observed {
        HomeDirectoryObservation::Found {
            directory: true,
            symlink: false,
        } => HomeDirectoryAction::Read,
        HomeDirectoryObservation::Found { .. } => HomeDirectoryAction::Invalid,
        HomeDirectoryObservation::Missing => HomeDirectoryAction::Absent,
        HomeDirectoryObservation::Failed(error) => HomeDirectoryAction::Failed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeReadStep {
    Absent,
    InspectDirectory,
    ReadBinding,
}

// Rule — Inspect the binding directory only after the state root has been seen.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures home_read_step_rule(root, present, action),
))]
pub fn home_read_step(root: bool, present: bool) -> HomeReadStep {
    if !present {
        HomeReadStep::Absent
    } else if root {
        HomeReadStep::InspectDirectory
    } else {
        HomeReadStep::ReadBinding
    }
}

// Rule — Only an empty, regular, non-symlink pre-publication writer can be ignored.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_initial_writer_rule(file, symlink, length, allowed),
))]
pub fn home_initial_writer(file: bool, symlink: bool, length: u64) -> bool {
    file && !symlink && length == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FreshHomeBinding<Sandbox, Home, Restore> {
    pub version: u8,
    pub sandbox: Sandbox,
    pub home: Home,
    pub generation: u64,
    pub restore: Option<Restore>,
}

// Rule — A newly bound home starts at format version two with its exact identity and no restore.
#[cfg_attr(verus_keep_ghost, verus_spec(binding =>
    ensures fresh_home_binding_rule(sandbox, home, generation, binding),
))]
pub fn fresh_home_binding<Sandbox, Home, Restore>(
    sandbox: Sandbox,
    home: Home,
    generation: u64,
) -> FreshHomeBinding<Sandbox, Home, Restore> {
    FreshHomeBinding {
        version: 2,
        sandbox,
        home,
        generation,
        restore: None,
    }
}

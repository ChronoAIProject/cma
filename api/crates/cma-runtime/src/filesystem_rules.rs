//! Check normalized paths and descriptor observations before retained filesystem effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("filesystem_rules_spec.rs");

use crate::decisions::relative_path_bytes;
use crate::enforcement::bytes_at;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PathPart<'a> {
    Prefix(&'a [u8]),
    Root,
    Current,
    Parent,
    Normal(&'a [u8]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures exact_path_part_rule(left, right, matched)))]
pub fn same_path_part(left: PathPart<'_>, right: PathPart<'_>) -> bool {
    match (left, right) {
        (PathPart::Prefix(a), PathPart::Prefix(b)) | (PathPart::Normal(a), PathPart::Normal(b)) => {
            a.len() == b.len() && bytes_at(a, b, 0)
        }
        (PathPart::Root, PathPart::Root)
        | (PathPart::Current, PathPart::Current)
        | (PathPart::Parent, PathPart::Parent) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures path_component_window_rule(
    left, left_start, right, right_start, count, matched
)))]
pub fn path_components_equal(
    left: &[PathPart<'_>], left_start: usize,
    right: &[PathPart<'_>], right_start: usize,
    count: usize,
) -> bool {
    if left_start > left.len() || right_start > right.len()
        || count > left.len() - left_start || count > right.len() - right_start
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            left@.len() <= usize::MAX,
            right@.len() <= usize::MAX,
            left_start as int + count as int <= left@.len(),
            right_start as int + count as int <= right@.len(),
            index <= count,
            forall|i: int| 0 <= i < index ==>
                path_part_matches(#[trigger] left@[left_start + i], #[trigger] right@[right_start + i]),
        decreases count - index,
    ))]
    while index < count {
        if !same_path_part(left[left_start + index], right[right_start + index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// Match a protected root relative to the public filesystem root, including removal ancestors.
#[cfg_attr(verus_keep_ghost, verus_spec(private => ensures runtime_root_coverage_rule(
    home, root, requested, remove, private
)))]
pub fn covers_protected_runtime_root(
    home: &[PathPart<'_>], root: &[PathPart<'_>], requested: &[PathPart<'_>], remove: bool,
) -> bool {
    let cma_home = [PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")];
    let home_prefix = if home.len() == 3 && path_components_equal(home, 0, &cma_home, 0, 3) {
        2
    } else {
        home.len()
    };
    if !path_components_equal(root, 0, home, 0, home_prefix) || root.len() < home_prefix {
        return false;
    }
    path_components_equal(requested, 0, root, home_prefix, root.len() - home_prefix)
        || (remove && path_components_equal(root, home_prefix, requested, 0, requested.len()))
}

/// Test both private roots with the same requested path and removal setting.
#[cfg_attr(verus_keep_ghost, verus_spec(private => ensures runtime_state_coverage_rule(
    home, state, checkpoint, requested, remove, private
)))]
pub fn covers_private_runtime_paths(
    home: &[PathPart<'_>], state: &[PathPart<'_>], checkpoint: &[PathPart<'_>],
    requested: &[PathPart<'_>], remove: bool,
) -> bool {
    covers_protected_runtime_root(home, state, requested, remove)
        || covers_protected_runtime_root(home, checkpoint, requested, remove)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures observed_relative_path_rule(
    original, converted, components, allowed
)))]
pub fn observed_relative_path_allowed(
    original: &str, converted: Option<&str>, components: &[PathPart<'_>],
) -> bool {
    if converted != Some(original) || !relative_path_bytes(original.as_bytes()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= components@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] components@[i]) is Normal,
        decreases components@.len() - index,
    ))]
    while index < components.len() {
        if !matches!(components[index], PathPart::Normal(_)) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalKind {
    Leaf,
    Directory,
    Descend(usize),
    Exhausted,
}

/// Use the observed mode and recursive setting to plan descriptor-relative deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures descriptor_removal_plan_rule(
    mode, type_mask, directory_type, recursive, depth, plan
)))]
pub fn plan_descriptor_removal(
    mode: u32, type_mask: u32, directory_type: u32, recursive: bool, depth: usize,
) -> RemovalKind {
    if mode & type_mask != directory_type {
        return RemovalKind::Leaf;
    }
    if !recursive {
        return RemovalKind::Directory;
    }
    match depth.checked_add(1) {
        Some(next) => RemovalKind::Descend(next),
        None => RemovalKind::Exhausted,
    }
}

/// Before unlinking a directory, require the original device and inode.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures descriptor_device_inode_rule(
    initial_device, initial_inode, current_device, current_inode, matched
)))]
pub fn descriptor_identity_matches(
    initial_device: u64, initial_inode: u64, current_device: u64, current_inode: u64,
) -> bool {
    initial_device == current_device && initial_inode == current_inode
}

/// Initialize the original removal request with its full entry budget at depth zero.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures descriptor_removal_start_rule(recursive, limit, start)))]
pub fn descriptor_removal_start(recursive: bool, limit: usize) -> DescriptorRemovalStart {
    DescriptorRemovalStart {
        removing: true,
        recursive,
        remaining: limit,
        depth: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DescriptorRemovalStart {
    pub removing: bool,
    pub recursive: bool,
    pub remaining: usize,
    pub depth: usize,
}

/// Check the original no-follow observation of a rename source.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures descriptor_rename_source_rule(mode, links, mask, regular, allowed)))]
pub fn descriptor_rename_source(mode: u32, links: u64, mask: u32, regular: u32) -> bool {
    mode & mask == regular && links == 1
}

/// Retain the caller flags and require all three descriptor-protection flags.
#[cfg_attr(verus_keep_ghost, verus_spec(flags => ensures descriptor_open_flags_rule(requested, no_follow, close_on_exec, nonblocking, flags)))]
pub fn descriptor_open_flags(
    requested: i32,
    no_follow: i32,
    close_on_exec: i32,
    nonblocking: i32,
) -> i32 {
    let flags = requested | no_follow | close_on_exec | nonblocking;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(flags == requested | (no_follow | close_on_exec | nonblocking)) by (bit_vector)
            requires flags == (((requested | no_follow) | close_on_exec) | nonblocking);
    }
    flags
}

/// Transfer the successful descriptor exactly, including descriptor zero.
#[cfg_attr(verus_keep_ghost, verus_spec(opened => ensures descriptor_open_result_rule(raw, opened)))]
pub fn descriptor_open_result(raw: i32) -> Option<i32> {
    if raw < 0 {
        None
    } else {
        Some(raw)
    }
}

/// Distinguish clean end of directory from a read error after a null entry.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures descriptor_directory_read_rule(errno, failure)))]
pub fn descriptor_directory_read_error(errno: i32) -> Option<i32> {
    if errno == 0 {
        None
    } else {
        Some(errno)
    }
}

/// Preserve the native zero-success convention for filesystem effects.
#[cfg_attr(verus_keep_ghost, verus_spec(success => ensures descriptor_effect_result_rule(status, success)))]
pub fn descriptor_effect_succeeded(status: i64) -> bool {
    status == 0
}

/// Reconcile only the native collision errors reported by a no-replace rename.
#[cfg_attr(verus_keep_ghost, verus_spec(collision => ensures descriptor_rename_collision_rule(errno, already_exists, nonempty, collision)))]
pub fn descriptor_rename_collision(errno: Option<i32>, already_exists: i32, nonempty: i32) -> bool {
    errno == Some(already_exists) || errno == Some(nonempty)
}

/// Select the native directory-removal flag only for a directory.
#[cfg_attr(verus_keep_ghost, verus_spec(flags => ensures descriptor_unlink_flags_rule(directory, remove_directory, flags)))]
pub fn descriptor_unlink_flags(directory: bool, remove_directory: i32) -> i32 {
    if directory {
        remove_directory
    } else {
        0
    }
}

/// Exclude only the two entries referring to this directory and its parent.
#[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures descriptor_entry_visible_rule(name@, visible)))]
pub fn descriptor_entry_visible(name: &[u8]) -> bool {
    !(name.len() == 1 && name[0] == b'.' || name.len() == 2 && name[0] == b'.' && name[1] == b'.')
}

/// Admit exactly the listing limit after adding an actual child entry.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures descriptor_listing_count_rule(count, limit, allowed)))]
pub fn descriptor_listing_count_allowed(count: usize, limit: usize) -> bool {
    count <= limit
}

/// A native operation may use one nonempty, ordinary component and no path separators.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures descriptor_component_rule(bytes@, allowed)))]
pub fn descriptor_component_allowed(bytes: &[u8]) -> bool {
    if bytes.is_empty()
        || (bytes.len() == 1 && bytes[0] == b'.')
        || (bytes.len() == 2 && bytes[0] == b'.' && bytes[1] == b'.')
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0
                && bytes@[i] != b'/' && bytes@[i] != b'\\',
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == 0 || bytes[index] == b'/' || bytes[index] == b'\\' {
            return false;
        }
        index += 1;
    }
    true
}

/// Select the descriptor root from the actual native path components.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DescriptorHome {
    Persistent,
    Fixture,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(root => ensures descriptor_home_rule(home, fixture, root)))]
pub fn descriptor_home(home: &[PathPart<'_>], fixture: bool) -> DescriptorHome {
    let retained = [PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(retained@ =~= seq![PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")]);
    }
    if home.len() == retained.len() && path_components_equal(home, 0, &retained, 0, 3) {
        DescriptorHome::Persistent
    } else if fixture {
        DescriptorHome::Fixture
    } else {
        DescriptorHome::Refused
    }
}

/// A nonempty path may traverse children with the caller's original creation intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures descriptor_descent_rule(path@, create, result)))]
pub fn descriptor_descent(path: &[u8], create: bool) -> Option<bool> {
    if path.is_empty() {
        None
    } else {
        Some(create)
    }
}

/// AlreadyExists preserves the named entry after a failed mkdir.
#[cfg_attr(verus_keep_ghost, verus_spec(exists => ensures descriptor_mkdir_existing_rule(errno, already_exists, exists)))]
pub fn descriptor_mkdir_existing(errno: Option<i32>, already_exists: i32) -> bool {
    errno == Some(already_exists)
}

/// Admit a named stage only when neither the original nor its directory is shared writable.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures descriptor_staging_policy_rule(original_mode, parent_mode, owner, effective_owner, allowed)))]
pub fn descriptor_staging_policy(
    original_mode: u32,
    parent_mode: u32,
    owner: u32,
    effective_owner: u32,
) -> bool {
    original_mode & 0o022 == 0 && owner == effective_owner && parent_mode & 0o022 == 0
}

/// Keep ordinary access bits from the retained file after checking the stage is private.
#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures descriptor_restore_mode_rule(stage, original, mode)))]
pub fn descriptor_restore_mode(stage: u32, original: u32) -> Option<u32> {
    if stage & 0o7777 & !0o600 != 0 {
        None
    } else {
        Some(original & 0o777)
    }
}

/// A stage ready to publish must have exactly the retained ordinary access bits.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures descriptor_publish_mode_rule(stage, original, allowed)))]
pub fn descriptor_publish_mode(stage: u32, original: u32) -> bool {
    stage & 0o7777 == original & 0o777
}

/// Admit the stage only with the retained file's exact user and group.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures descriptor_stage_owner_rule(observed, retained, allowed)))]
pub fn descriptor_stage_owner(observed: (u32, u32), retained: (u32, u32)) -> bool {
    observed.0 == retained.0 && observed.1 == retained.1
}

/// Check the entire observed file version using the retained digest's exact bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures descriptor_file_version_rule(observed@, retained@, matched)))]
pub fn descriptor_file_version_matches(observed: &[u8], retained: &[u8]) -> bool {
    let matched = observed.len() == retained.len() && bytes_at(observed, retained, 0);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(matched == same_bytes(observed@, retained@));
        if matched {
            assert(crate::enforcement::matches_at(observed@, retained@, 0));
            assert forall|i: int| 0 <= i < observed@.len()
                implies #[trigger] observed@[i] == retained@[i] by {
                assert(observed@[0 + i] == retained@[i]);
            };
            assert(observed@ =~= retained@);
        } else if observed@ == retained@ {
            assert(crate::enforcement::matches_at(observed@, retained@, 0)) by {
                assert forall|i: int| 0 <= i < retained@.len()
                    implies #[trigger] observed@[0 + i] == retained@[i] by {
                    assert(observed@[i] == retained@[i]);
                };
            };
            assert(same_bytes(observed@, retained@));
        }
    }
    matched
}

/// Keep the same inclusive byte bound before and after reading the held file.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures descriptor_file_size_rule(size, limit, allowed)))]
pub fn descriptor_file_size_allowed(size: u64, limit: u64) -> bool {
    size <= limit
}

/// Read one byte beyond the admitted wire bound to detect a file that grows.
#[cfg_attr(verus_keep_ghost, verus_spec(probe =>
    requires limit < u64::MAX,
    ensures descriptor_read_probe_rule(limit, probe)
))]
pub fn descriptor_read_probe(limit: u64) -> u64 {
    limit + 1
}

/// A file read must request a positive number of bytes within the wire bound.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures agent_file_read_bound_rule(requested, maximum, allowed)))]
pub fn agent_file_read_bound(requested: u64, maximum: u64) -> bool {
    requested != 0 && requested <= maximum
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentFileWriteIntent {
    File,
    Directory,
    RefuseDirectoryContent,
}

/// Directory writes may carry neither decoded content nor an expected version.
#[cfg_attr(verus_keep_ghost, verus_spec(intent => ensures agent_file_write_intent_rule(directory, bytes, expected, intent)))]
pub fn agent_file_write_intent(
    directory: bool,
    bytes: usize,
    expected: Option<&[u8]>,
) -> AgentFileWriteIntent {
    if !directory {
        AgentFileWriteIntent::File
    } else if bytes == 0 && expected.is_none() {
        AgentFileWriteIntent::Directory
    } else {
        AgentFileWriteIntent::RefuseDirectoryContent
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentFileVersion {
    Replay,
    Write,
    Occupied,
    Changed,
}

/// Apply the existing-target and expected-version precedence after observing the target.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_file_version_rule(current, desired, expected, plan)))]
pub fn agent_file_version(
    current: Option<&[u8]>,
    desired: &[u8],
    expected: Option<&[u8]>,
) -> AgentFileVersion {
    let Some(current) = current else {
        return if expected.is_none() { AgentFileVersion::Write } else { AgentFileVersion::Changed };
    };
    if current.len() == desired.len() && descriptor_file_version_matches(current, desired) {
        return AgentFileVersion::Replay;
    }
    match expected {
        None => AgentFileVersion::Occupied,
        Some(expected) if current.len() == expected.len() && descriptor_file_version_matches(current, expected) => AgentFileVersion::Write,
        Some(_) => AgentFileVersion::Changed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentFilePublication<T, U> {
    Verified(T),
    Replace(u32, U),
    Create,
}

/// Carry the original retained handle or observed target into the selected publication path.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_file_publication_rule(verified, previous, plan)))]
pub fn agent_file_publication<T, U>(
    verified: Option<T>,
    previous: Option<(u32, U)>,
) -> AgentFilePublication<T, U> {
    match (verified, previous) {
        (Some(original), _) => AgentFilePublication::Verified(original),
        (None, Some((mode, previous))) => AgentFilePublication::Replace(mode, previous),
        (None, None) => AgentFilePublication::Create,
    }
}

/// Choose staging access and ordinary mode from the selected publication and observed metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_file_staging_rule(publication, read_write, write_only, mode, plan)))]
pub fn agent_file_staging<T, U>(
    publication: &AgentFilePublication<T, U>,
    read_write: i32,
    write_only: i32,
    mode: u32,
) -> (i32, u32) {
    match publication {
        AgentFilePublication::Verified(_) => (read_write, mode),
        AgentFilePublication::Replace(previous, _) => (write_only, previous & 0o777),
        AgentFilePublication::Create => (write_only, mode),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentFileEntryKind {
    Directory,
    Regular,
    Symlink,
    Other,
}

/// List only the three admitted native file kinds without following symlinks.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures agent_file_entry_kind_rule(mode, mask, directory, regular, symlink, kind)))]
pub fn agent_file_entry_kind(
    mode: u32,
    mask: u32,
    directory: u32,
    regular: u32,
    symlink: u32,
) -> AgentFileEntryKind {
    let kind = mode & mask;
    if kind == directory {
        AgentFileEntryKind::Directory
    } else if kind == regular {
        AgentFileEntryKind::Regular
    } else if kind == symlink {
        AgentFileEntryKind::Symlink
    } else {
        AgentFileEntryKind::Other
    }
}

/// Only the leading dot makes a listed name hidden.
#[cfg_attr(verus_keep_ghost, verus_spec(hidden => ensures agent_file_hidden_rule(name@, hidden)))]
pub fn agent_file_hidden(name: &[u8]) -> bool {
    !name.is_empty() && name[0] == b'.'
}

/// Clamp a negative native size to zero on a listed entry.
#[cfg_attr(verus_keep_ghost, verus_spec(size => ensures agent_file_entry_size_rule(native, size)))]
pub fn agent_file_entry_size(native: i64) -> u64 {
    if native < 0 {
        0
    } else {
        native as u64
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentFileErrorKind {
    Missing,
    Denied,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentFileError {
    Missing,
    Denied,
    Traversal,
    Unavailable,
}

/// Keep the standard library's named error kinds ahead of native traversal errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_file_error_rule(kind, errno, symlink_loop, not_directory, result)))]
pub fn agent_file_error(
    kind: AgentFileErrorKind,
    errno: Option<i32>,
    symlink_loop: i32,
    not_directory: i32,
) -> AgentFileError {
    match kind {
        AgentFileErrorKind::Missing => AgentFileError::Missing,
        AgentFileErrorKind::Denied => AgentFileError::Denied,
        AgentFileErrorKind::Other if errno == Some(symlink_loop) || errno == Some(not_directory) => {
            AgentFileError::Traversal
        }
        AgentFileErrorKind::Other => AgentFileError::Unavailable,
    }
}

/// Log a cleanup error unless it reports an already absent entry.
#[cfg_attr(verus_keep_ghost, verus_spec(log => ensures agent_file_cleanup_error_rule(code@, log)))]
pub fn agent_file_cleanup_error(code: &[u8]) -> bool {
    code.len() != b"file_not_found".len() || !descriptor_file_version_matches(code, b"file_not_found")
}

/// Match a Wire-validated request against the configured Sandbox and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures agent_file_identity_rule(requested, sandbox, generation, accepted)))]
pub fn agent_file_identity(
    requested: Option<(&[u8], u64)>,
    sandbox: &[u8],
    generation: u64,
) -> bool {
    let Some((owner, observed)) = requested else {
        return false;
    };
    observed == generation && owner.len() == sandbox.len()
        && descriptor_file_version_matches(owner, sandbox)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeIoKind {
    Missing,
    Occupied,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeParent<E> {
    Directory,
    Missing,
    WrongType,
    Unavailable(E),
}

/// A Home parent is a real directory. Keep absence distinct from all other failures.
#[cfg_attr(verus_keep_ghost, verus_spec(parent => ensures agent_home_parent_rule(observation, parent)))]
pub fn agent_home_parent<E>(observation: Result<AgentFileEntryKind, (HomeIoKind, E)>) -> HomeParent<E> {
    match observation {
        Ok(AgentFileEntryKind::Directory) => HomeParent::Directory,
        Ok(_) => HomeParent::WrongType,
        Err((HomeIoKind::Missing, _)) => HomeParent::Missing,
        Err((_, error)) => HomeParent::Unavailable(error),
    }
}

/// Even a symlink occupies the Home name. Only the missing tag means absence.
#[cfg_attr(verus_keep_ghost, verus_spec(presence => ensures agent_home_presence_rule(observation, presence)))]
pub fn agent_home_presence<E>(observation: Result<(), (HomeIoKind, E)>) -> Result<bool, E> {
    match observation {
        Ok(()) => Ok(true),
        Err((HomeIoKind::Missing, _)) => Ok(false),
        Err((_, error)) => Err(error),
    }
}

/// A publication or staging collision uses the existing-name outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(collision => ensures agent_home_collision_rule(kind, collision)))]
pub fn agent_home_collision(kind: HomeIoKind) -> bool {
    matches!(kind, HomeIoKind::Occupied)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomePlanCount {
    Allowed,
    Overflow,
    Limit,
}

/// Keep arithmetic failure ahead of the named entry and skill limits.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures agent_home_plan_count_rule(
    files, links, skills, max_entries, max_skills, count
)))]
pub fn agent_home_plan_count(
    files: usize, links: usize, skills: usize, max_entries: usize, max_skills: usize,
) -> HomePlanCount {
    let Some(entries) = files.checked_add(links) else {
        return HomePlanCount::Overflow;
    };
    let Some(entries) = entries.checked_add(skills) else {
        return HomePlanCount::Overflow;
    };
    if entries > max_entries || skills > max_skills {
        HomePlanCount::Limit
    } else {
        HomePlanCount::Allowed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeFileBytes {
    Total(usize),
    Oversize,
    Overflow,
}

/// Reject a large individual file before considering the accumulated size.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures agent_home_file_bytes_rule(total, bytes, maximum, next)))]
pub fn agent_home_file_bytes(total: usize, bytes: usize, maximum: usize) -> HomeFileBytes {
    if bytes > maximum {
        return HomeFileBytes::Oversize;
    }
    match total.checked_add(bytes) {
        Some(next) => HomeFileBytes::Total(next),
        None => HomeFileBytes::Overflow,
    }
}

/// Accept the exact aggregate limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures agent_home_total_bytes_rule(total, maximum, allowed)))]
pub fn agent_home_total_bytes(total: usize, maximum: usize) -> bool {
    total <= maximum
}

/// A stage that establishes a new Home requires the final name to be free.
/// Adopting an existing Home skips the name probe.
#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures agent_home_probe_target_rule(adopting, probe)))]
pub fn agent_home_probe_target(adopting: bool) -> bool {
    !adopting
}

/// The first attempt keeps the digest name. Later attempts append the attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(suffix => ensures agent_home_stage_suffix_rule(attempt, suffix)))]
pub fn agent_home_stage_suffix(attempt: u32) -> Option<u32> {
    if attempt == 0 {
        None
    } else {
        Some(attempt)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomePlannedKind {
    File,
    Symlink,
    Skill,
}

/// The native entry must have the exact planned kind.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_home_entry_kind_rule(
    kind, observed, valid
)))]
pub fn agent_home_entry_kind(
    kind: HomePlannedKind, observed: AgentFileEntryKind,
) -> bool {
    matches!(
        (kind, observed),
        (HomePlannedKind::File, AgentFileEntryKind::Regular)
            | (HomePlannedKind::Symlink, AgentFileEntryKind::Symlink)
            | (HomePlannedKind::Skill, AgentFileEntryKind::Directory)
    )
}

/// A previously planned entry at the observed location is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures agent_home_plan_slot_rule(previous, free)))]
pub fn agent_home_plan_slot<T>(previous: Option<T>) -> bool {
    previous.is_none()
}

/// A planned link target must contain a nonempty sequence of non-NUL bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_home_link_text_rule(target@, valid)))]
pub fn agent_home_link_text(target: &[u8]) -> bool {
    if target.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= target@.len(),
            target@.len() > 0,
            forall|i: int| 0 <= i < index ==> (#[trigger] target@[i]) != 0,
        decreases target@.len() - index,
    ))]
    while index < target.len() {
        if target[index] == 0 {
            return false;
        }
        index += 1;
    }
    true
}

/// Test the lexical Home prefix using complete native path components.
#[cfg_attr(verus_keep_ghost, verus_spec(inside => ensures agent_home_lexical_prefix_rule(path@, root@, inside)))]
pub fn agent_home_lexical_prefix(path: &[PathPart<'_>], root: &[PathPart<'_>]) -> bool {
    path_components_equal(path, 0, root, 0, root.len())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeTemplateEntry {
    SkipSymlink,
    Skip,
    Traverse,
    Copy,
}

/// Select a template effect from the native entry type.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_home_template_entry_rule(
    symlink, directory, file, action
)))]
pub fn agent_home_template_entry(
    symlink: bool,
    directory: bool,
    file: bool,
) -> HomeTemplateEntry {
    if symlink {
        HomeTemplateEntry::SkipSymlink
    } else if directory {
        HomeTemplateEntry::Traverse
    } else if file {
        HomeTemplateEntry::Copy
    } else {
        HomeTemplateEntry::Skip
    }
}

/// Only UTF-8 names under the Skills subtree enter the hard-link cache.
/// SQLite sidecars and files named with a .db suffix always use copies.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures agent_home_template_hardlink_rule(
    first, observed_name, allowed
)))]
pub fn agent_home_template_hardlink(first: Option<PathPart<'_>>, observed_name: Option<&[u8]>) -> bool {
    let Some(PathPart::Normal(component)) = first else {
        return false;
    };
    if !descriptor_file_version_matches(component, b"skills") {
        return false;
    }
    let Some(name) = observed_name else {
        return false;
    };
    if name.len() >= 3 && bytes_at(name, b".db", name.len() - 3) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= name@.len(),
            observed_name == Some(name),
            first == Some(PathPart::Normal(component)),
            component@ == b"skills"@,
            forall|i: int| 0 <= i < index ==> !crate::enforcement::matches_at(name@, b".sqlite"@, i),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if bytes_at(name, b".sqlite", index) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(observed_name == Some(name));
                assert(0 <= index < name@.len());
                assert(crate::enforcement::matches_at(name@, b".sqlite"@, index as int));
                assert(!(forall|i: int| 0 <= i < name@.len() ==>
                    !#[trigger] crate::enforcement::matches_at(name@, b".sqlite"@, i)));
                assert(agent_home_template_hardlink_rule(first, observed_name, false));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeTemplateFailure<E> {
    Copy(E),
    Panic,
}

/// Observe workers in collection order and retain the first failure in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures agent_home_template_worker_rule(
    previous, joined, failure
)))]
pub fn agent_home_template_worker<E, P>(
    previous: Option<HomeTemplateFailure<E>>,
    joined: Result<Result<(), E>, P>,
) -> Option<HomeTemplateFailure<E>> {
    if previous.is_some() {
        return previous;
    }
    match joined {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(HomeTemplateFailure::Copy(error)),
        Err(_) => Some(HomeTemplateFailure::Panic),
    }
}

/// A parent component can consume an ordinary component, never the lexical root.
#[cfg_attr(verus_keep_ghost, verus_spec(pop => ensures agent_home_lexical_pop_rule(last, pop)))]
pub fn agent_home_lexical_pop(last: Option<PathPart<'_>>) -> bool {
    matches!(last, Some(PathPart::Normal(_) | PathPart::Current | PathPart::Parent))
}

/// Without Skills, verify materialized output before leaving the blocking filesystem stage.
#[cfg_attr(verus_keep_ghost, verus_spec(verify => ensures agent_home_verify_in_stage_rule(skills, verify)))]
pub fn agent_home_verify_in_stage(skills: usize) -> bool {
    skills == 0
}

/// Multiple entries use at most four workers with rounded-up chunks.
#[cfg_attr(verus_keep_ghost, verus_spec(chunk => ensures agent_home_template_chunk_rule(entries, chunk)))]
pub fn agent_home_template_chunk(entries: usize) -> Option<usize> {
    if entries <= 1 {
        return None;
    }
    if entries <= 4 {
        return Some(1);
    }
    let whole = entries / 4;
    Some(whole + if entries % 4 == 0 { 0 } else { 1 })
}

/// Reuse the observed cache path only after reading its ready marker.
#[cfg_attr(verus_keep_ghost, verus_spec(reused => ensures agent_home_template_ready_rule(value, ready, reused)))]
pub fn agent_home_template_ready<T>(value: T, ready: bool) -> Option<T> {
    if ready {
        Some(value)
    } else {
        None
    }
}

/// A failed exclusive rename can use an already ready target observed after that failure.
#[cfg_attr(verus_keep_ghost, verus_spec(cleanup => ensures agent_home_template_publish_rule(outcome, cleanup)))]
pub fn agent_home_template_publish<E>(outcome: Result<(), (E, bool)>) -> Result<bool, E> {
    match outcome {
        Ok(()) => Ok(false),
        Err((_, true)) => Ok(true),
        Err((error, false)) => Err(error),
    }
}

/// Retain the inclusive archive bound and the original overflow convention.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures checkpoint_capture_room_rule(buffered, incoming, limit, fits)))]
pub fn checkpoint_capture_room(buffered: u64, incoming: u64, limit: u64) -> bool {
    match buffered.checked_add(incoming) {
        Some(size) => size <= limit,
        None => limit == u64::MAX,
    }
}

/// Reopening a source file requires the retained native kind and exact size.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures checkpoint_capture_source_rule(kind, size, retained, current)))]
pub fn checkpoint_capture_source(kind: AgentFileEntryKind, size: u64, retained: u64) -> bool {
    matches!(kind, AgentFileEntryKind::Regular) && size == retained
}

/// Require both the captured length and the complete encoded digest bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures checkpoint_capture_copy_rule(
    captured, retained, digest, expected, matched
)))]
pub fn checkpoint_capture_copy(
    captured: u64, retained: u64, digest: &[u8], expected: Option<&[u8]>,
) -> bool {
    if captured != retained {
        return false;
    }
    match expected {
        Some(expected) => descriptor_file_version_matches(digest, expected),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointTemporaryRemoval {
    Directory,
    File,
}

/// Select the native operation for the observed temporary path.
#[cfg_attr(verus_keep_ghost, verus_spec(removal => ensures checkpoint_capture_temporary_rule(directory, removal)))]
pub fn checkpoint_capture_temporary(directory: bool) -> CheckpointTemporaryRemoval {
    if directory {
        CheckpointTemporaryRemoval::Directory
    } else {
        CheckpointTemporaryRemoval::File
    }
}

/// A successful zero-byte read marks the end of the captured file.
#[cfg_attr(verus_keep_ghost, verus_spec(eof => ensures checkpoint_capture_eof_rule(bytes, eof)))]
pub fn checkpoint_capture_eof(bytes: usize) -> bool {
    bytes == 0
}

/// Use the write count returned by the compressor's backing writer.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures checkpoint_capture_written_rule(buffered, written, next)))]
pub fn checkpoint_capture_written(buffered: u64, written: u64) -> Option<u64> {
    buffered.checked_add(written)
}

/// Before the Unix epoch the original temporary timestamp is zero.
#[cfg_attr(verus_keep_ghost, verus_spec(stamp => ensures checkpoint_capture_timestamp_rule(nanos, stamp)))]
pub fn checkpoint_capture_timestamp(nanos: Option<u128>) -> u128 {
    match nanos {
        Some(value) => value,
        None => 0,
    }
}

/// Native path equality keeps every normalized component and the exact depth.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures checkpoint_capture_path_equal_rule(left@, right@, same)))]
pub fn checkpoint_capture_path_equal(left: &[PathPart<'_>], right: &[PathPart<'_>]) -> bool {
    left.len() == right.len() && path_components_equal(left, 0, right, 0, left.len())
}

/// Commit evidence uses either of the two existing exact lowercase-hex lengths.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures repository_commit_text_rule(value@, valid)))]
pub fn repository_commit_text(value: &[u8]) -> bool {
    crate::enforcement::lower_hex(value, 40) || crate::enforcement::lower_hex(value, 64)
}

/// Match a retained repository value byte for byte when one exists.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures repository_retained_bytes_rule(retained, observed@, matched)))]
pub fn repository_retained_bytes(retained: Option<&[u8]>, observed: &[u8]) -> bool {
    match retained {
        None => true,
        Some(expected) => descriptor_file_version_matches(expected, observed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RepositoryPublicAdmission {
    Allowed,
    SelectedConnection,
    DifferentCommit,
}

/// Refuse a selected connection before checking the retained public commit.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures repository_public_admission_rule(
    connection, retained, commit@, admission
)))]
pub fn repository_public_admission(
    connection: bool, retained: Option<&[u8]>, commit: &[u8],
) -> RepositoryPublicAdmission {
    if connection {
        return RepositoryPublicAdmission::SelectedConnection;
    }
    if let Some(expected) = retained {
        if !descriptor_file_version_matches(expected, commit) {
            return RepositoryPublicAdmission::DifferentCommit;
        }
    }
    RepositoryPublicAdmission::Allowed
}

/// When a connection was selected, the source must name its admitted commit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures repository_selected_binding_rule(
    selected, requested, resolved@, allowed
)))]
pub fn repository_selected_binding(
    selected: bool, requested: Option<&[u8]>, resolved: &[u8],
) -> bool {
    !selected || match requested {
        None => false,
        Some(value) => descriptor_file_version_matches(value, resolved),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RepositoryHttpRead {
    Read,
    Connection,
    Missing,
    PublicGone,
    Unavailable,
}

/// Preserve the original public and connected response policies.
/// RFC 9110 sections 15.3–15.5 define HTTP's success, redirection and client-error status classes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_http_read_rule(status, public, result)))]
pub fn repository_http_read(status: u16, public: bool) -> RepositoryHttpRead {
    if public {
        match status {
            200 => RepositoryHttpRead::Read,
            401 | 403 | 404 | 410 => RepositoryHttpRead::PublicGone,
            _ => RepositoryHttpRead::Unavailable,
        }
    } else {
        match status {
            200..=299 => RepositoryHttpRead::Read,
            401 | 403 => RepositoryHttpRead::Connection,
            404 | 409 | 422 => RepositoryHttpRead::Missing,
            _ => RepositoryHttpRead::Unavailable,
        }
    }
}

/// Only these four ZIP Unix type fields can appear in the source archive.
/// The mode constants follow POSIX sys/stat.h; the zero kind is the existing ZIP default.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures repository_archive_mode_rule(mode, allowed)))]
pub fn repository_archive_mode(mode: u32) -> bool {
    matches!(mode & 0o170000, 0 | 0o040000 | 0o100000 | 0o120000)
}

/// Return the original default directory/file ZIP modes when the mode is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_archive_default_mode_rule(mode, directory, result)))]
pub fn repository_archive_default_mode(mode: Option<u32>, directory: bool) -> u32 {
    match mode {
        Some(mode) => mode,
        None if directory => 0o040755,
        None => 0o100644,
    }
}

/// Keep the native symlink classification distinct from the archive directory flag.
#[cfg_attr(verus_keep_ghost, verus_spec(link => ensures repository_archive_link_rule(mode, link)))]
pub fn repository_archive_link(mode: u32) -> bool {
    mode & 0o170000 == 0o120000
}

/// Preserve the executable bit when reducing a ZIP file to the ordinary file mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_archive_permissions_rule(mode, result)))]
pub fn repository_archive_permissions(mode: u32) -> u32 {
    if mode & 0o111 != 0 { 0o755 } else { 0o644 }
}

/// Source evidence must be a regular file with at most 64 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures repository_source_pin_rule(kind, bytes, valid)))]
pub fn repository_source_pin(kind: AgentFileEntryKind, bytes: u64) -> bool {
    matches!(kind, AgentFileEntryKind::Regular) && bytes <= 64
}

/// Recognize the reserved Git metadata component with ASCII case folding.
#[cfg_attr(verus_keep_ghost, verus_spec(protected => ensures repository_git_component_rule(component@, protected)))]
pub fn repository_git_component(component: &[u8]) -> bool {
    component.len() == 4 && component[0] == b'.'
        && (component[1] == b'g' || component[1] == b'G')
        && (component[2] == b'i' || component[2] == b'I')
        && (component[3] == b't' || component[3] == b'T')
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RepositoryArchivePath {
    Entry,
    Root,
    InvalidRoot,
    SourcePin,
    Submodules,
}

/// Distinguish the archive root and the two reserved exact source paths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_archive_path_rule(relative@, directory, result)))]
pub fn repository_archive_path(relative: &[u8], directory: bool) -> RepositoryArchivePath {
    if relative.is_empty() {
        return if directory { RepositoryArchivePath::Root } else { RepositoryArchivePath::InvalidRoot };
    }
    if descriptor_file_version_matches(relative, b".cma-source-pin") {
        return RepositoryArchivePath::SourcePin;
    }
    if descriptor_file_version_matches(relative, b".gitmodules") {
        return RepositoryArchivePath::Submodules;
    }
    RepositoryArchivePath::Entry
}

/// The decoded file must have exactly the originally advertised extent.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures repository_archive_extent_rule(decoded, expected, matched)))]
pub fn repository_archive_extent(decoded: u64, expected: u64) -> bool {
    decoded == expected
}

/// A repository source with an explicit selector retains that selector.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures repository_reference_rule(requested, fallback, selected)))]
pub fn repository_reference<'a>(
    requested: Option<&'a str>, fallback: Option<&'a str>,
) -> Option<&'a str> {
    if requested.is_some() {
        return requested;
    }
    match fallback {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RepositoryArchivePlacement {
    Accepted,
    Shadowed,
    DirectoryLink,
}

/// Inspect every proper ancestor in the complete archive index before admitting a directory link.
#[cfg_attr(verus_keep_ghost, verus_spec(placement => ensures repository_archive_placement_rule(
    ancestors@, mode, directory, placement
)))]
pub fn repository_archive_placement(
    ancestors: &[Option<bool>], mode: u32, directory: bool,
) -> RepositoryArchivePlacement {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= ancestors@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] ancestors@[i]) != Some(false),
        decreases ancestors@.len() - index,
    ))]
    while index < ancestors.len() {
        if ancestors[index] == Some(false) {
            return RepositoryArchivePlacement::Shadowed;
        }
        index += 1;
    }
    if directory && repository_archive_link(mode) {
        RepositoryArchivePlacement::DirectoryLink
    } else {
        RepositoryArchivePlacement::Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceLocation {
    Absent,
    Original,
    Successor,
    Unexpected,
}

/// A differing identity belongs to a successor only at the published name.
#[cfg_attr(verus_keep_ghost, verus_spec(location => ensures workspace_removal_location_rule(
    observed, expected@, position, location
)))]
pub fn workspace_removal_location(
    observed: Option<&[u8]>, expected: &[u8], position: usize,
) -> WorkspaceLocation {
    match observed {
        None => WorkspaceLocation::Absent,
        Some(identity) if descriptor_file_version_matches(identity, expected) => WorkspaceLocation::Original,
        Some(_) if position == 0 => WorkspaceLocation::Successor,
        Some(_) => WorkspaceLocation::Unexpected,
    }
}

/// Stop before a second observed directory could replace the first one's evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(ambiguous => ensures workspace_removal_ambiguous_rule(
    existing, ambiguous
)))]
pub fn workspace_removal_ambiguous<T>(existing: Option<T>) -> bool {
    existing.is_some()
}

/// Require the observed device or mount identity before proceeding.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures workspace_removal_identity_rule(
    expected, actual, matched
)))]
pub fn workspace_removal_identity(expected: u64, actual: u64) -> bool {
    actual == expected
}

/// Check the original Workspace marker type and its maximum byte count.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_removal_marker_rule(kind, bytes, allowed)))]
pub fn workspace_removal_marker(kind: AgentFileEntryKind, bytes: u64) -> bool {
    matches!(kind, AgentFileEntryKind::Regular) && bytes <= 64
}

/// The validated path may descend through normal relative components only.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_removal_component_rule(part, allowed)))]
pub fn workspace_removal_component(part: PathPart<'_>) -> bool {
    matches!(part, PathPart::Normal(_))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceTrashPrefix<'a> {
    Held,
    Workspace(&'a str),
    Legacy,
}

/// A held move takes precedence over a published name with a Workspace digest.
#[cfg_attr(verus_keep_ghost, verus_spec(prefix => ensures workspace_removal_prefix_rule(held, workspace, prefix)))]
pub fn workspace_removal_prefix(held: bool, workspace: Option<&str>) -> WorkspaceTrashPrefix<'_> {
    if held {
        return WorkspaceTrashPrefix::Held;
    }
    match workspace {
        Some(id) => WorkspaceTrashPrefix::Workspace(id),
        None => WorkspaceTrashPrefix::Legacy,
    }
}

/// Only the current format may recover a legacy record without an explicit source.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures workspace_removal_record_source_rule(
    historical, saved, live, source
)))]
pub fn workspace_removal_record_source<T>(historical: bool, saved: Option<T>, live: T) -> Option<T> {
    match saved {
        Some(source) => Some(source),
        None if historical => None,
        None => Some(live),
    }
}

/// Historical removal also admits the exact preparing and removing locations.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_removal_source_rule(
    historical, source@, published@, preparing@, removing@, allowed
)))]
pub fn workspace_removal_source(
    historical: bool, source: &[PathPart<'_>], published: &[PathPart<'_>],
    preparing: &[PathPart<'_>], removing: &[PathPart<'_>],
) -> bool {
    checkpoint_capture_path_equal(source, published)
        || (historical && (checkpoint_capture_path_equal(source, preparing)
            || checkpoint_capture_path_equal(source, removing)))
}

/// Retain the optional Workspace only for a real .git directory.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures workspace_removal_artifact_rule(kind, read)))]
pub fn workspace_removal_artifact(kind: AgentFileEntryKind) -> Option<bool> {
    match kind {
        AgentFileEntryKind::Directory => Some(true),
        AgentFileEntryKind::Regular => Some(false),
        _ => None,
    }
}

/// Determine whether a qualified trash name carries the exact digest width.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures workspace_removal_digest_rule(length, qualified)))]
pub fn workspace_removal_digest(length: usize) -> bool {
    length == 64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Absent,
    Original,
    Successor,
}

/// A live inspection retains only the original Workspace at its published name.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures workspace_removal_live_rule(presence, name, source)))]
pub fn workspace_removal_live<T>(presence: Presence, name: T) -> Option<T> {
    if matches!(presence, Presence::Original) {
        Some(name)
    } else {
        None
    }
}

/// Only a historical request may inspect the preparing and removing locations.
#[cfg_attr(verus_keep_ghost, verus_spec(all_locations => ensures workspace_removal_inspection_rule(
    historical, all_locations
)))]
pub fn workspace_removal_inspection(historical: bool) -> bool {
    historical
}

/// Require an observed Home directory, rejecting absence, other types and failed reads.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_removal_parent_rule(parent, allowed)))]
pub fn workspace_removal_parent<E>(parent: HomeParent<E>) -> bool {
    matches!(parent, HomeParent::Directory)
}

/// Descend only through an actual directory in the no-follow metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_removal_directory_rule(kind, allowed)))]
pub fn workspace_removal_directory(kind: AgentFileEntryKind) -> bool {
    matches!(kind, AgentFileEntryKind::Directory)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceTrashName {
    Workspace { digest_start: usize, digest_end: usize, operation_start: usize },
    Artifact { operation_start: usize },
    Legacy,
}

/// The first delimiter after the Workspace prefix must follow exactly 64 digest bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures workspace_removal_trash_name_rule(name@, route)))]
pub fn workspace_removal_trash_name(name: &[u8]) -> WorkspaceTrashName {
    if bytes_at(name, &[b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-'], 0) {
        let mut index = 10;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                10 <= index <= name@.len(),
                crate::enforcement::matches_at(name@, seq![b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-'], 0),
                forall|i: int| 10 <= i < index ==> (#[trigger] name@[i]) != b'-',
            decreases name@.len() - index,
        ))]
        while index < name.len() && name[index] != b'-' {
            index += 1;
        }
        if index < name.len() && workspace_removal_digest(index - 10) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(index == 74);
                assert(name@[74] == b'-');
                assert(name@[0int + 0] == seq![b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-'][0]);
                assert(name@[0] == b'w');
                assert(!crate::enforcement::matches_at(name@, seq![b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-'], 0)) by {
                    if crate::enforcement::matches_at(name@, seq![b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-'], 0) {
                        assert(name@[0int + 0] == seq![b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-'][0]);
                    }
                };
            }
            return WorkspaceTrashName::Workspace { digest_start: 10, digest_end: index, operation_start: index + 1 };
        }
    }
    if bytes_at(name, &[b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-'], 0) {
        WorkspaceTrashName::Artifact { operation_start: 10 }
    } else {
        WorkspaceTrashName::Legacy
    }
}

/// A trash target must be the same no-follow directory on the original Home device.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures workspace_trash_owned_rule(
    kind, expected_device, expected_inode, observed_device, observed_inode, matched
)))]
pub fn workspace_trash_owned(
    kind: AgentFileEntryKind, expected_device: u64, expected_inode: u64,
    observed_device: u64, observed_inode: u64,
) -> bool {
    workspace_removal_directory(kind)
        && descriptor_identity_matches(expected_device, expected_inode, observed_device, observed_inode)
}

/// Only direct children of the Home can carry a workspace identity marker.
#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures workspace_trash_identity_probe_rule(count, probe)))]
pub fn workspace_trash_identity_probe(count: usize) -> bool {
    count == 1
}

/// Bind every recorded identifier before accepting the stored source.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures workspace_trash_record_rule(
    operation@, workspace@, name@, saved_operation@, saved_workspace@, saved_name@, matched
)))]
pub fn workspace_trash_record(
    operation: &[u8], workspace: &[u8], name: &[u8],
    saved_operation: &[u8], saved_workspace: &[u8], saved_name: &[u8],
) -> bool {
    descriptor_file_version_matches(operation, saved_operation)
        && descriptor_file_version_matches(workspace, saved_workspace)
        && descriptor_file_version_matches(name, saved_name)
}

/// Reject a historical successor when there is no saved record or original source.
#[cfg_attr(verus_keep_ghost, verus_spec(refuse => ensures workspace_trash_successor_rule(
    historical, presence, refuse
)))]
pub fn workspace_trash_successor(historical: bool, presence: Presence) -> bool {
    historical && matches!(presence, Presence::Successor)
}

/// Use the retained path only after the exact original identity was confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures workspace_trash_release_rule(
    presence, source
)))]
pub fn workspace_trash_release(presence: Presence) -> bool {
    !matches!(presence, Presence::Original)
}

/// Select the scope-specific isolation record name.
#[cfg_attr(verus_keep_ghost, verus_spec(prefix => ensures workspace_trash_record_prefix_rule(
    historical, prefix
)))]
pub fn workspace_trash_record_prefix(historical: bool) -> &'static str {
    if historical { "historical-" } else { "" }
}

/// A move's initial observation may require a verified replay or a fresh move.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_trash_move_rule(
    current, action
)))]
pub fn workspace_trash_move<T, E>(current: Result<T, (HomeIoKind, E)>) -> Result<Option<T>, E> {
    match current {
        Ok(value) => Ok(Some(value)),
        Err((HomeIoKind::Missing, _)) => Ok(None),
        Err((_, error)) => Err(error),
    }
}


/// The trash root and all of its descendants are outside the movable namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_trash_relative_rule(parts@, allowed)))]
pub fn workspace_trash_relative(parts: &[PathPart<'_>]) -> bool {
    match parts.first() {
        Some(PathPart::Normal(name)) => !descriptor_file_version_matches(name, b".trash"),
        _ => true,
    }
}

/// Preserve a historical mismatch while mapping other errors to the cleanup refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(mismatch => ensures workspace_trash_mismatch_rule(code@, mismatch)))]
pub fn workspace_trash_mismatch(code: &[u8]) -> bool {
    descriptor_file_version_matches(code, b"workspace_incarnation_mismatch")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceTrashAfterRename {
    Preserve,
    Restore,
    Refuse,
}

/// Restore only a still-owned inode whose Workspace verification failed.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_trash_after_rename_rule(
    kind, device, inode, current_device, current_inode, workspace_id, checkout, action
)))]
pub fn workspace_trash_after_rename(
    kind: AgentFileEntryKind, device: u64, inode: u64, current_device: u64, current_inode: u64,
    workspace_id: Option<&str>, checkout: Option<(AgentFileEntryKind, u64, u64)>,
) -> WorkspaceTrashAfterRename {
    if !workspace_removal_directory(kind)
        || !descriptor_identity_matches(device, inode, current_device, current_inode)
    {
        return WorkspaceTrashAfterRename::Refuse;
    }
    if workspace_id.is_none() {
        return WorkspaceTrashAfterRename::Preserve;
    }
    if let Some((checkout_kind, dev, ino)) = checkout {
        if workspace_removal_directory(checkout_kind)
            && descriptor_identity_matches(device, inode, dev, ino)
        {
            return WorkspaceTrashAfterRename::Preserve;
        }
    }
    WorkspaceTrashAfterRename::Restore
}


/// Look up the reclaim authorization only for a matching directory at that exact path.
#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures workspace_trash_authorization_rule(
    kind, device, inode, current_device, current_inode, path@, reclaiming@, probe
)))]
pub fn workspace_trash_authorization(
    kind: AgentFileEntryKind, device: u64, inode: u64, current_device: u64, current_inode: u64,
    path: &[PathPart<'_>], reclaiming: &[PathPart<'_>],
) -> bool {
    workspace_removal_directory(kind)
        && descriptor_identity_matches(device, inode, current_device, current_inode)
        && checkpoint_capture_path_equal(path, reclaiming)
}
/// The durable held entry is checked before the legacy alias for the same identity.
#[cfg_attr(verus_keep_ghost, verus_spec(paths => ensures workspace_trash_release_order_rule(held, legacy, paths@)))]
pub fn workspace_trash_release_order<T>(held: T, legacy: T) -> [T; 2] {
    [held, legacy]
}

/// A retry checks the ready entry, then the reclaiming entry, then the legacy alias.
#[cfg_attr(verus_keep_ghost, verus_spec(paths => ensures workspace_trash_replay_order_rule(ready, reclaiming, legacy, paths@)))]
pub fn workspace_trash_replay_order<T>(ready: T, reclaiming: T, legacy: Option<T>) -> [Option<T>; 3] {
    [Some(ready), Some(reclaiming), legacy]
}

/// A durable isolation marker skips the earlier hold and sync effects.
#[cfg_attr(verus_keep_ghost, verus_spec(resume => ensures workspace_trash_resume_rule(isolated, resume)))]
pub fn workspace_trash_resume(isolated: bool) -> bool {
    !isolated
}

/// Retain the absence result only after a successful published-name inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(absent => ensures workspace_unpublished_rule(observed, absent)))]
pub fn workspace_unpublished<E>(observed: Result<Presence, E>) -> bool {
    matches!(observed, Ok(Presence::Absent | Presence::Successor))
}

/// A resumed discard requires the recorded inode and carries the recorded naming device.
#[cfg_attr(verus_keep_ghost, verus_spec(binding => ensures workspace_checkpoint_inode_rule(
    checkpoint, inode, binding,
)))]
pub fn workspace_checkpoint_inode(checkpoint: Option<(u64, u64)>, inode: u64) -> Result<Option<u64>, ()> {
    match checkpoint {
        Some((device, original)) if original == inode => Ok(Some(device)),
        Some(_) => Err(()),
        None => Ok(None),
    }
}

/// Bind the source pin to the saved checkpoint, including exact absence.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures workspace_staged_source_rule(
    observed, saved, same,
)))]
pub fn workspace_staged_source(observed: Option<&[u8]>, saved: Option<&[u8]>) -> bool {
    match (observed, saved) {
        (None, None) => true,
        (Some(observed), Some(saved)) => descriptor_file_version_matches(observed, saved),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceStagingPhase {
    Cloned,
    SetupDone,
    Published,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceStagingPublication {
    Refuse,
    FinishSetup,
    VerifyPublished,
}

/// Only a durable setup result can authorize a first publication.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_staging_publication_rule(phase, plan)))]
pub fn workspace_staging_publication(phase: WorkspaceStagingPhase) -> WorkspaceStagingPublication {
    match phase {
        WorkspaceStagingPhase::Cloned => WorkspaceStagingPublication::Refuse,
        WorkspaceStagingPhase::SetupDone => WorkspaceStagingPublication::FinishSetup,
        WorkspaceStagingPhase::Published => WorkspaceStagingPublication::VerifyPublished,
    }
}

/// Checkpoint evidence accepts both ASCII hex cases for both Git digest widths.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures workspace_staging_commit_rule(value@, valid)))]
pub fn workspace_staging_commit(value: &[u8]) -> bool {
    if value.len() != 40 && value.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value@.len(),
            forall|i: int| 0 <= i < index ==> workspace_staging_hex(#[trigger] value@[i]),
        decreases value@.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        if !(byte.is_ascii_digit()
            || (b'a'..=b'f').contains(&byte)
            || (b'A'..=b'F').contains(&byte))
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceStagingCommand<'a> {
    pub index: u32,
    pub exit_code: i32,
    pub stdout: &'a [u8],
    pub stderr: &'a [u8],
}

/// A clone has no receipts. Later phases require a complete successful receipt set and a quiet writer.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_staging_phase_rule(
    phase, running, total, commands@, allowed
)))]
pub fn workspace_staging_phase(
    phase: WorkspaceStagingPhase, running: bool, total: usize, commands: &[WorkspaceStagingCommand<'_>],
) -> bool {
    if matches!(phase, WorkspaceStagingPhase::Cloned) {
        return commands.is_empty();
    }
    if running || commands.len() != total {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= commands@.len(),
            forall|i: int| 0 <= i < index ==> workspace_receipt_at(#[trigger] commands@[i], i),
        decreases commands@.len() - index,
    ))]
    while index < commands.len() {
        let receipt = &commands[index];
        if index != receipt.index as usize
            || receipt.exit_code != 0
            || receipt.stdout.len() != 64
            || !workspace_staging_commit(receipt.stdout)
            || receipt.stderr.len() != 64
            || !workspace_staging_commit(receipt.stderr)
        {
            return false;
        }
        index += 1;
    }
    true
}

/// A registered writer still owns the staged entry until the blocking task completes.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_staging_clear_rule(
    observed, plan
)))]
pub fn workspace_staging_clear<E>(
    observed: Option<Result<AgentFileEntryKind, (HomeIoKind, E)>>,
) -> Result<Option<bool>, Option<E>> {
    match observed {
        Some(Ok(kind)) => Ok(Some(workspace_removal_directory(kind))),
        Some(Err((HomeIoKind::Missing, _))) => Ok(None),
        Some(Err((_, error))) => Err(Some(error)),
        None => Err(None),
    }
}

/// The launcher supplies its own Git configuration and inherits other environment keys.
#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures git_inherited_key_rule(name@, retain)))]
pub fn git_inherited_key(name: &[u8]) -> bool {
    name.len() < 4 || name[0] != b'G' || name[1] != b'I' || name[2] != b'T' || name[3] != b'_'
}

/// Keep local-file protocol configuration tied to the same mode as its count.
#[cfg_attr(verus_keep_ghost, verus_spec(config => ensures git_source_config_rule(local, config)))]
pub fn git_source_config(local: bool) -> (&'static str, Option<(&'static str, &'static str)>) {
    if local {
        ("3", Some(("protocol.file.allow", "always")))
    } else {
        ("2", None)
    }
}

/// Only affirmative directory evidence authorizes opening a retained reference.
#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures git_retained_directory_rule(observed, present)))]
pub fn git_retained_directory<E>(observed: Result<bool, E>) -> bool {
    matches!(observed, Ok(true))
}

/// Checkout operations may outlast the ordinary Git deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures git_deadline_rule(checkout, seconds)))]
pub fn git_deadline(checkout: bool) -> u64 {
    if checkout { 600 } else { 120 }
}

/// Zero bytes ends the pipe. Drain later input even after the retained output is full.
#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures git_output_chunk_rule(current, read, retain)))]
pub fn git_output_chunk(current: usize, read: usize) -> Option<usize> {
    if read == 0 {
        return None;
    }
    let remaining = (64usize * 1024).saturating_sub(current);
    Some(read.min(remaining))
}

/// Replace the Unicode C0 and C1 control ranges before trimming a diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(clean => ensures git_output_character_rule(character, clean)))]
pub fn git_output_character(character: char) -> char {
    let scalar = character as u32;
    if scalar <= 0x1f || (0x7f <= scalar && scalar <= 0x9f) {
        ' '
    } else {
        character
    }
}

/// A session is established unless the native setsid call returns its failure sentinel.
#[cfg_attr(verus_keep_ghost, verus_spec(started => ensures git_session_started_rule(status, started)))]
pub fn git_session_started(status: i32) -> bool {
    status != -1
}

/// Derive a signal target only from a representable positive session leader.
#[cfg_attr(verus_keep_ghost, verus_spec(group => ensures git_session_group_rule(pid, group)))]
pub fn git_session_group(pid: Option<u32>) -> Option<i32> {
    match pid {
        Some(pid) if 0 < pid && pid <= i32::MAX as u32 => Some(-(pid as i32)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GitExit {
    Success,
    Failure,
    FailureWithDiagnostic,
}

/// Use cleaned stderr only for an unsuccessful exit with a diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures git_exit_rule(success, stderr@, result)))]
pub fn git_exit(success: bool, stderr: &[u8]) -> GitExit {
    if success {
        GitExit::Success
    } else if stderr.is_empty() {
        GitExit::Failure
    } else {
        GitExit::FailureWithDiagnostic
    }
}

/// Name the native operation that failed while collecting a Git pipe.
#[cfg_attr(verus_keep_ghost, verus_spec(operation => ensures git_output_operation_rule(join_failed, operation)))]
pub fn git_output_operation(join_failed: bool) -> &'static str {
    if join_failed { "join" } else { "read" }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GitLooseSelector {
    Object,
    Head,
    Branch,
    Refuse,
}

/// An initial loose selector is an exact object ID, HEAD, or a heads reference.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures git_loose_selector_rule(selector@, route)))]
pub fn git_loose_selector(selector: &[u8]) -> GitLooseSelector {
    if repository_commit_text(selector) {
        GitLooseSelector::Object
    } else if descriptor_file_version_matches(selector, b"HEAD") {
        GitLooseSelector::Head
    } else if bytes_at(selector, b"refs/heads/", 0) {
        GitLooseSelector::Branch
    } else {
        GitLooseSelector::Refuse
    }
}

/// The symbolic record must name a reference under refs/ and keeps its original suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures git_symbolic_ref_rule(record@, start)))]
pub fn git_symbolic_ref(record: &[u8]) -> Option<usize> {
    if bytes_at(record, b"ref: refs/", 0) {
        Some(5)
    } else {
        None
    }
}

/// Inspect at most four records after reading the initial loose reference.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures git_loose_ref_limit_rule(count)))]
pub fn git_loose_ref_limit() -> usize {
    4
}

/// Loose reference paths contain only native normal components.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures git_ref_components_rule(parts@, valid)))]
pub fn git_ref_components(parts: &[PathPart<'_>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= parts@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] parts@[i]) is Normal,
        decreases parts@.len() - index,
    ))]
    while index < parts.len() {
        if !matches!(parts[index], PathPart::Normal(_)) {
            return false;
        }
        index += 1;
    }
    true
}

/// Bound a held loose reference and probe one byte beyond the same limit for growth.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures git_loose_file_rule(regular, size, plan)))]
pub fn git_loose_file(regular: bool, size: u64) -> Option<(u64, u64)> {
    let bound = 256;
    if regular && descriptor_file_size_allowed(size, bound) {
        Some((bound, descriptor_read_probe(bound)))
    } else {
        None
    }
}

/// A decompressed object is usable only after a complete read of its exact commit header.
#[cfg_attr(verus_keep_ghost, verus_spec(commit => ensures git_object_header_rule(read, header@, commit)))]
pub fn git_object_header<E>(read: Result<(), E>, header: &[u8]) -> bool {
    read.is_ok() && descriptor_file_version_matches(header, b"commit ")
}

/// Lead the worktree sync to the named administrative path only on an exact gitdir prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures git_worktree_admin_rule(linked@, start)))]
pub fn git_worktree_admin(linked: &[u8]) -> Option<usize> {
    if bytes_at(linked, b"gitdir: ", 0) {
        Some(8)
    } else {
        None
    }
}

/// Read the names from the exact native workspace/.worktrees/worktree shape.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures worktree_relative_names_rule(home@, candidate@, names)))]
pub fn worktree_relative_names<'a>(
    home: &[PathPart<'_>],
    candidate: &[PathPart<'a>],
) -> Option<(&'a [u8], &'a [u8])> {
    let depth = home.len();
    if depth > candidate.len() || candidate.len() - depth != 3
        || !agent_home_lexical_prefix(candidate, home)
    {
        return None;
    }
    match (candidate[depth], candidate[depth + 1], candidate[depth + 2]) {
        (PathPart::Normal(workspace), PathPart::Normal(parent), PathPart::Normal(worktree))
            if descriptor_file_version_matches(parent, b".worktrees") =>
        {
            Some((workspace, worktree))
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorktreeBase {
    Resolved,
    ResolveStaged,
    ResolveAndCheckBranch,
}

/// Keep the staged digest shortcut and check an existing branch only in direct mode.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures worktree_base_rule(staging, base@, route)))]
pub fn worktree_base(staging: bool, base: &[u8]) -> WorktreeBase {
    if !staging {
        WorktreeBase::ResolveAndCheckBranch
    } else if repository_commit_text(base) {
        WorktreeBase::Resolved
    } else {
        WorktreeBase::ResolveStaged
    }
}

/// Report a regular file, affirmative absence, or the original metadata error.
#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures worktree_regular_file_rule(observed, present)))]
pub fn worktree_regular_file<E>(
    observed: Result<AgentFileEntryKind, (HomeIoKind, E)>,
) -> Result<bool, E> {
    match observed {
        Ok(kind) => Ok(matches!(kind, AgentFileEntryKind::Regular)),
        Err((HomeIoKind::Missing, _)) => Ok(false),
        Err((_, error)) => Err(error),
    }
}

/// A failed reservation can be re-used only after checking the existing branch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorktreeReservation<E> {
    Reserved,
    InspectExisting(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures worktree_reservation_rule(observed, route)))]
pub fn worktree_reservation<T, E>(observed: Result<T, E>) -> WorktreeReservation<E> {
    match observed {
        Ok(_) => WorktreeReservation::Reserved,
        Err(error) => WorktreeReservation::InspectExisting(error),
    }
}

/// During a reservation retry, missing references preserve the reservation failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_retry_reference_rule(reference, reservation, result)))]
pub fn worktree_retry_reference<E>(reference: Result<bool, E>, reservation: E) -> Result<(), E> {
    match reference {
        Ok(true) => Ok(()),
        Ok(false) => Err(reservation),
        Err(error) => Err(error),
    }
}

/// Leave a failed stage for retained recovery. Only direct add uses immediate cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_checkout_rule(staged, observation, result)))]
pub fn worktree_checkout<T, E>(staged: bool, observation: Result<T, E>) -> Result<T, (bool, E)> {
    match observation {
        Ok(output) => Ok(output),
        Err(error) => Err((!staged, error)),
    }
}

/// Export takes one projected request and one existing destination directory.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures snapshot_export_arguments_rule(count, accepted)))]
pub fn snapshot_export_arguments(count: usize) -> bool {
    count == 2
}

/// Neither the source nor the output may contain the other.
#[cfg_attr(verus_keep_ghost, verus_spec(separate => ensures snapshot_export_separate_rule(source@, output@, separate)))]
pub fn snapshot_export_separate(source: &[PathPart<'_>], output: &[PathPart<'_>]) -> bool {
    !agent_home_lexical_prefix(source, output) && !agent_home_lexical_prefix(output, source)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum SnapshotExportMount {
    Source,
    Output,
}

/// Captured mounts must be read-only and the output must be writable.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures snapshot_export_mount_rule(role, read_only, admitted)))]
pub fn snapshot_export_mount(role: SnapshotExportMount, read_only: bool) -> bool {
    match role {
        SnapshotExportMount::Source => read_only,
        SnapshotExportMount::Output => !read_only,
    }
}

/// Check the original sandbox and Runtime generation before reading Home identity.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures snapshot_export_source_rule(source.0@, source.1, request.0@, request.1, matches)))]
pub fn snapshot_export_source(source: (&[u8], u64), request: (&[u8], u64)) -> bool {
    descriptor_file_version_matches(source.0, request.0) && source.1 == request.1
}

/// The mounted Home must have the exact identity named by the export request.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures snapshot_export_home_rule(actual, requested@, matches)))]
pub fn snapshot_export_home(actual: Option<&[u8]>, requested: &[u8]) -> bool {
    match actual {
        Some(actual) => descriptor_file_version_matches(actual, requested),
        None => false,
    }
}

/// One more enumerated slot is allowed only before the limit is reached.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures snapshot_export_slot_rule(directory, symlink, count, limit, admitted)))]
pub fn snapshot_export_slot(directory: bool, symlink: bool, count: usize, limit: usize) -> bool {
    directory && !symlink && count < limit
}

/// A missing export record is absent. Other native open errors are preserved.
#[cfg_attr(verus_keep_ghost, verus_spec(opened => ensures snapshot_export_open_rule(observation, opened)))]
pub fn snapshot_export_open<T, E>(observation: Result<T, (HomeIoKind, E)>) -> Result<Option<T>, E> {
    match observation {
        Ok(file) => Ok(Some(file)),
        Err((HomeIoKind::Missing, _)) => Ok(None),
        Err((_, error)) => Err(error),
    }
}

/// A collision may inspect the existing record. Other link errors are final.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures snapshot_export_link_rule(observation, route)))]
pub fn snapshot_export_link<E>(observation: Result<(), (HomeIoKind, E)>) -> Result<Option<E>, E> {
    match observation {
        Ok(()) => Ok(None),
        Err((HomeIoKind::Occupied, error)) => Ok(Some(error)),
        Err((_, error)) => Err(error),
    }
}

/// POSIX fstatvfs reports the read-only property through the supplied ST_RDONLY bit.
#[cfg_attr(verus_keep_ghost, verus_spec(read_only => ensures snapshot_export_read_only_rule(flags, read_only_bit, read_only)))]
pub fn snapshot_export_read_only(flags: u64, read_only_bit: u64) -> bool {
    let read_only = flags & read_only_bit != 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(read_only == (flags & read_only_bit != 0)) by (bit_vector)
            requires read_only == ((flags & read_only_bit) != 0);
    }
    read_only
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SnapshotExportRecord {
    Publish,
    Replay,
    Refuse,
}

/// Choose publication by comparing the two original typed records.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    requires forall|left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
    ensures snapshot_export_record_rule(retained, requested, equal, action),
))]
pub fn snapshot_export_record<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    retained: Option<&'a T>,
    requested: &'a T,
    equal: F,
) -> SnapshotExportRecord {
    match retained {
        None => SnapshotExportRecord::Publish,
        Some(retained) if equal(retained, requested) => SnapshotExportRecord::Replay,
        Some(_) => SnapshotExportRecord::Refuse,
    }
}

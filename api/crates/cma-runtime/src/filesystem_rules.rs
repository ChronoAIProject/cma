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

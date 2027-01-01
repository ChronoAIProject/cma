use super::{metadata_policy::archive_metadata_matches, Entry, Kind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tree_identity_spec.rs");

// Rule — Match every ordered entry from the original capture.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures archive_tree_identity_rule(expected@, observed@, equal)))]
pub fn archive_tree_matches(expected: &[Entry], observed: &[Entry]) -> bool {
    if expected.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected.len() == observed.len(),
            index <= expected.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] archive_entry_equal(&expected@[i], &observed@[i]),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if !archive_entries_match(&expected[index], &observed[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Preserve the kind and payload, all metadata, path and ordered attributes.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures archive_entry_identity_rule(expected, observed, equal)))]
pub fn archive_entries_match(expected: &Entry, observed: &Entry) -> bool {
    archive_attributes_match(&expected.attributes, &observed.attributes)
        && archive_paths_match(&expected.path, &observed.path)
        && archive_metadata_matches(&expected.metadata, &observed.metadata)
        && archive_kinds_match(&expected.kind, &observed.kind)
}

// Rule — Match the original component text at every ordered path position.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures archive_path_identity_rule(expected@, observed@, equal)))]
pub fn archive_paths_match(expected: &[String], observed: &[String]) -> bool {
    if expected.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected.len() == observed.len(),
            index <= expected.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] expected@[i])@ == observed@[i]@,
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if expected[index].as_str() != observed[index].as_str() {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Match each retained attribute name and value at its original position.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures archive_attribute_identity_rule(expected@, observed@, equal)))]
pub fn archive_attributes_match(
    expected: &[(String, String)],
    observed: &[(String, String)],
) -> bool {
    if expected.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected.len() == observed.len(),
            index <= expected.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] archive_attribute_pair_equal(&expected@[i], &observed@[i]),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        let (expected_name, expected_value) = &expected[index];
        let (observed_name, observed_value) = &observed[index];
        if expected_name.as_str() != observed_name.as_str()
            || expected_value.as_str() != observed_value.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!archive_attribute_pair_equal(&expected@[index as int], &observed@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Match the exact entry kind and the original symlink target text when present.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures archive_kind_identity_rule(expected, observed, equal)))]
pub fn archive_kinds_match(expected: &Kind, observed: &Kind) -> bool {
    match (expected, observed) {
        (Kind::Directory, Kind::Directory)
        | (Kind::File, Kind::File)
        | (Kind::Socket, Kind::Socket)
        | (Kind::Fifo, Kind::Fifo) => true,
        (Kind::Symlink { target: expected }, Kind::Symlink { target: observed }) => {
            expected.as_str() == observed.as_str()
        }
        _ => false,
    }
}

// Rule — Match each original restored key and retained kind in map order.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures restored_membership_rule(expected@, observed@, equal)))]
pub fn archive_restored_members_match(
    expected: &[(&[String], &Kind)],
    observed: &[(&[String], &Kind)],
) -> bool {
    if expected.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected.len() == observed.len(),
            index <= expected.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] restored_member_equal(expected@[i], observed@[i]),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if !archive_restored_member_matches(expected[index], observed[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Match the original path and kind without losing the symlink target.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures restored_member_rule(expected, observed, equal)))]
pub fn archive_restored_member_matches(
    expected: (&[String], &Kind),
    observed: (&[String], &Kind),
) -> bool {
    archive_paths_match(expected.0, observed.0) && archive_kinds_match(expected.1, observed.1)
}

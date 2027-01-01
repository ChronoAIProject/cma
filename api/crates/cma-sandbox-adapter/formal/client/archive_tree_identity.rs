use cma_sandbox_adapter::archive_source::{tree_identity::*, Entry, Kind};
use vstd::prelude::*;

verus! {

pub fn check_archive_tree(expected: &[Entry], observed: &[Entry]) {
    let same = archive_tree_matches(expected, observed);
    let ghost difference = expected@.len() != observed@.len()
        || exists |i: int| 0 <= i < expected@.len() && i < observed@.len()
            && !#[trigger] archive_entry_equal(&expected@[i], &observed@[i]);
    assert(!same == difference); // checks archive_tree_identity_rule with check_archive_tree in archive_tree_identity_preserves_all_ordered_fields
    let empty: &[Entry] = &[];
    let empty_match = archive_tree_matches(empty, empty);
    assert(empty_match);
}

pub fn check_archive_entry(expected: &Entry, observed: &Entry) {
    let same = archive_entries_match(expected, observed);
    let paths = archive_paths_match(&expected.path, &observed.path);
    let attrs = archive_attributes_match(&expected.attributes, &observed.attributes);
    let kinds = archive_kinds_match(&expected.kind, &observed.kind);
    let ghost exact = paths && attrs && kinds
        && expected.metadata.device == observed.metadata.device
        && expected.metadata.inode == observed.metadata.inode
        && expected.metadata.mode == observed.metadata.mode
        && expected.metadata.uid == observed.metadata.uid
        && expected.metadata.gid == observed.metadata.gid
        && expected.metadata.length == observed.metadata.length
        && expected.metadata.links == observed.metadata.links
        && (expected.metadata.modified_seconds, expected.metadata.modified_nanos)
            == (observed.metadata.modified_seconds, observed.metadata.modified_nanos)
        && (expected.metadata.changed_seconds, expected.metadata.changed_nanos)
            == (observed.metadata.changed_seconds, observed.metadata.changed_nanos);
    assert(same == exact); // checks archive_entry_identity_rule with check_archive_entry in archive_tree_identity_preserves_all_ordered_fields
}

pub fn check_archive_path(expected: &[String], observed: &[String]) {
    let same = archive_paths_match(expected, observed);
    let ghost difference = expected@.len() != observed@.len()
        || exists |i: int| 0 <= i < expected@.len() && i < observed@.len()
            && (#[trigger] expected@[i])@ != observed@[i]@;
    assert(!same == difference); // checks archive_path_identity_rule with check_archive_path in archive_tree_identity_preserves_all_ordered_fields
    let empty: &[String] = &[];
    let empty_match = archive_paths_match(empty, empty);
    assert(empty_match);
}

pub fn check_archive_attributes(expected: &[(String, String)], observed: &[(String, String)]) {
    let same = archive_attributes_match(expected, observed);
    assert forall |i: int|
        #![trigger archive_attribute_pair_equal(&expected@[i], &observed@[i])]
        #![trigger expected@[i]]
        0 <= i < expected@.len() && i < observed@.len()
        implies archive_attribute_pair_equal(&expected@[i], &observed@[i])
            == ((expected@[i].0@, expected@[i].1@) == (observed@[i].0@, observed@[i].1@)) by {};
    let ghost match_all = expected@.len() == observed@.len()
        && forall |i: int| 0 <= i < expected@.len()
            ==> ((#[trigger] expected@[i]).0@, expected@[i].1@) == (observed@[i].0@, observed@[i].1@);
    assert(same == match_all); // checks archive_attribute_identity_rule with check_archive_attributes in archive_tree_identity_preserves_all_ordered_fields
    let empty: &[(String, String)] = &[];
    let empty_match = archive_attributes_match(empty, empty);
    assert(empty_match);
}

pub fn check_archive_kind(expected: &Kind, observed: &Kind) {
    let same = archive_kinds_match(expected, observed);
    let ghost exact = (expected is Directory && observed is Directory)
        || (expected is File && observed is File)
        || (expected is Socket && observed is Socket)
        || (expected is Fifo && observed is Fifo)
        || match (expected, observed) {
            (Kind::Symlink { target: a }, Kind::Symlink { target: b }) => a@ == b@,
            _ => false,
        };
    assert(same == exact); // checks archive_kind_identity_rule with check_archive_kind in archive_tree_identity_preserves_all_ordered_fields
    let same_file = archive_kinds_match(&Kind::File, &Kind::File);
    let wrong_kind = archive_kinds_match(&Kind::File, &Kind::Directory);
    assert(same_file && !wrong_kind);
}

spec fn membership_pair(expected: (&[String], &Kind), observed: (&[String], &Kind)) -> bool {
    let left = expected.0@;
    let right = observed.0@;
    let same_path = left.len() == right.len()
        && forall |j: int| 0 <= j < left.len() ==> (#[trigger] left[j])@ == right[j]@;
    let first = expected.1;
    let second = observed.1;
    let same_kind = (first is Directory && second is Directory)
        || (first is File && second is File)
        || (first is Socket && second is Socket)
        || (first is Fifo && second is Fifo)
        || match (first, second) {
            (Kind::Symlink { target: a }, Kind::Symlink { target: b }) => a@ == b@,
            _ => false,
        };
    same_path && same_kind
}

pub fn check_restored_member(expected: (&[String], &Kind), observed: (&[String], &Kind)) {
    let same = archive_restored_member_matches(expected, observed);
    assert(same == membership_pair(expected, observed)); // checks restored_member_rule with check_restored_member in archive_restore_finish_requires_the_original_membership
    let root: &[String] = &[];
    let same_root = archive_restored_member_matches((root, &Kind::Directory), (root, &Kind::Directory));
    let changed_kind = archive_restored_member_matches((root, &Kind::Directory), (root, &Kind::File));
    assert(same_root && !changed_kind);
}

pub fn check_restored_membership(expected: &[(&[String], &Kind)], observed: &[(&[String], &Kind)]) {
    let same = archive_restored_members_match(expected, observed);
    assert forall |i: int|
        #![trigger membership_pair(expected@[i], observed@[i])]
        #![trigger restored_member_equal(expected@[i], observed@[i])]
        0 <= i < expected@.len() && i < observed@.len()
        implies membership_pair(expected@[i], observed@[i])
            == restored_member_equal(expected@[i], observed@[i]) by {};
    let ghost exact = expected@.len() == observed@.len()
        && forall |i: int| 0 <= i < expected@.len()
            ==> #[trigger] membership_pair(expected@[i], observed@[i]);
    assert(same == exact); // checks restored_membership_rule with check_restored_membership in archive_restore_finish_requires_the_original_membership
    let root: &[String] = &[];
    let expected_root: [(&[String], &Kind); 1] = [(root, &Kind::Directory)];
    let empty: &[(&[String], &Kind)] = &[];
    let same_empty = archive_restored_members_match(empty, empty);
    let missing_root = archive_restored_members_match(&expected_root, empty);
    assert(same_empty && !missing_root);
}
}

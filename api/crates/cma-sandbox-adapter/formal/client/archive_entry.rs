use cma_sandbox_adapter::archive_source::entry_policy::{
    archive_entry_kind, archive_restore_failed, archive_restore_slot_was_vacant,
    archive_restore_symlink_allowed, archive_symlink_bytes, archive_traverses_directory,
    archived_entry_readable, ArchiveEntryKind, Kind,
};
use vstd::prelude::*;

verus! {

pub fn check_archive_entry_kind(mode: u32) {
    let kind = archive_entry_kind(mode);
    let ghost type_bits = (mode >> 12) & 15u32;
    proof {
        assert((((mode >> 12) & 15u32) == 4) == (mode & 0o17_0000 == 0o4_0000)) by (bit_vector);
        assert((((mode >> 12) & 15u32) == 8) == (mode & 0o17_0000 == 0o10_0000)) by (bit_vector);
        assert((((mode >> 12) & 15u32) == 12) == (mode & 0o17_0000 == 0o14_0000)) by (bit_vector);
        assert((((mode >> 12) & 15u32) == 1) == (mode & 0o17_0000 == 0o1_0000)) by (bit_vector);
        assert((((mode >> 12) & 15u32) == 10) == (mode & 0o17_0000 == 0o12_0000)) by (bit_vector);
    }
    let ghost exact =
        ((kind matches Some(ArchiveEntryKind::Directory)) == (type_bits == 4))
        && ((kind matches Some(ArchiveEntryKind::File)) == (type_bits == 8))
        && ((kind matches Some(ArchiveEntryKind::Socket)) == (type_bits == 12))
        && ((kind matches Some(ArchiveEntryKind::Fifo)) == (type_bits == 1))
        && ((kind matches Some(ArchiveEntryKind::Symlink)) == (type_bits == 10))
        && ((kind is None) == (type_bits != 4 && type_bits != 8 && type_bits != 12
            && type_bits != 1 && type_bits != 10));
    assert(exact); // checks archive_entry_kind_rule with check_archive_entry_kind in archive_entry_kind_preserves_native_mode_bits
    let regular = archive_entry_kind(0o100644);
    let socket = archive_entry_kind(0o140600);
    let unsupported = archive_entry_kind(0o060600);
    proof {
        assert(0o100644u32 & 0o17_0000 == 0o10_0000) by (bit_vector);
        assert(0o140600u32 & 0o17_0000 == 0o14_0000) by (bit_vector);
        assert(0o060600u32 & 0o17_0000 == 0o6_0000) by (bit_vector);
    }
    assert((regular matches Some(ArchiveEntryKind::File))
        && (socket matches Some(ArchiveEntryKind::Socket)) && unsupported is None);
}

pub fn check_archive_symlink_bytes(observed: isize, capacity: usize) {
    let length = archive_symlink_bytes(observed, capacity);
    let ghost exact = match length {
        Some(bytes) => observed >= 0 && bytes as int == observed as int && bytes < capacity,
        None => observed < 0 || observed as int >= capacity as int,
    };
    assert(exact); // checks archive_symlink_bytes_rule with check_archive_symlink_bytes in archive_symlink_read_requires_spare_capacity
    let failure = archive_symlink_bytes(-1, 65_536);
    let complete = archive_symlink_bytes(65_535, 65_536);
    let filled = archive_symlink_bytes(65_536, 65_536);
    assert(failure is None && complete == Some(65_535usize) && filled is None);
}

pub fn check_archive_traverse_directory(kind: ArchiveEntryKind) {
    let visit = archive_traverses_directory(kind);
    let ghost leaf = kind is File || kind is Socket || kind is Fifo || kind is Symlink;
    assert(visit == !leaf); // checks archive_traverse_directory_rule with check_archive_traverse_directory in archive_entry_kind_preserves_native_mode_bits
    let directory = archive_traverses_directory(ArchiveEntryKind::Directory);
    let symlink = archive_traverses_directory(ArchiveEntryKind::Symlink);
    assert(directory && !symlink);
}

pub fn check_archived_entry_readable(kind: &Kind, depth: usize) {
    let result = archived_entry_readable(kind, depth);
    let ghost forbidden = depth == 0 || kind is Directory || kind is Symlink || kind is Socket || kind is Fifo;
    assert(!result == forbidden); // checks archived_entry_readable_rule with check_archived_entry_readable in archived_entry_reader_requires_a_file_below_the_root
    let root = archived_entry_readable(&Kind::File, 0);
    let leaf = archived_entry_readable(&Kind::File, 1);
    let socket = archived_entry_readable(&Kind::Socket, 1);
    assert(!root && leaf && !socket);
}

pub fn check_archive_restore_failure(previous_failure: bool, addition: &Result<u8, u8>) {
    let failed = archive_restore_failed(previous_failure, addition);
    assert(!failed == (!previous_failure && addition is Ok)); // checks archive_restore_failure_rule with check_archive_restore_failure in archive_restore_entry_boundary
    let original_success = archive_restore_failed(false, &Ok::<u8, u8>(1));
    let original_failure = archive_restore_failed(false, &Err::<u8, u8>(2));
    let later_success = archive_restore_failed(true, &Ok::<u8, u8>(1));
    assert(!original_success && original_failure && later_success);
}

pub fn check_archive_restore_slot(previous: &Option<Kind>) {
    let vacant = archive_restore_slot_was_vacant(previous);
    assert(!vacant == (previous is Some)); // checks archive_restore_slot_rule with check_archive_restore_slot in archive_restore_entry_boundary
    let empty = archive_restore_slot_was_vacant(&None);
    let taken = archive_restore_slot_was_vacant(&Some(Kind::Directory));
    assert(empty && !taken);
}

pub fn check_archive_restore_symlink(target: &[u8]) {
    let allowed = archive_restore_symlink_allowed(target);
    let ghost has_zero = exists |i: int| 0 <= i < target@.len() && #[trigger] target@[i] == 0;
    assert(!allowed == has_zero); // checks archive_restore_symlink_rule with check_archive_restore_symlink in archive_restore_entry_boundary
    let valid = archive_restore_symlink_allowed(&[b'/', 255u8]);
    let invalid = archive_restore_symlink_allowed(&[b'/', 0u8]);
    assert(valid && !invalid);
}

}

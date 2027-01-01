verus! {

pub open spec fn archive_entry_kind_rule(mode: u32, kind: Option<ArchiveEntryKind>) -> bool {
    let tag = mode & 0o17_0000;
    match kind {
        Some(ArchiveEntryKind::Directory) => tag == 0o4_0000,
        Some(ArchiveEntryKind::File) => tag == 0o10_0000,
        Some(ArchiveEntryKind::Socket) => tag == 0o14_0000,
        Some(ArchiveEntryKind::Fifo) => tag == 0o1_0000,
        Some(ArchiveEntryKind::Symlink) => tag == 0o12_0000,
        None => tag != 0o4_0000 && tag != 0o10_0000 && tag != 0o14_0000
            && tag != 0o1_0000 && tag != 0o12_0000,
    }
}

pub open spec fn archive_symlink_bytes_rule(observed: isize, capacity: usize, length: Option<usize>) -> bool {
    match length {
        Some(bytes) => bytes as int == observed as int && bytes < capacity,
        None => observed < 0 || observed as int >= capacity as int,
    }
}

pub open spec fn archive_traverse_directory_rule(kind: ArchiveEntryKind, recurse: bool) -> bool {
    recurse == (kind is Directory)
}

pub open spec fn archived_entry_readable_rule(kind: &Kind, depth: usize, result: bool) -> bool {
    result == (kind is File && 0 < depth)
}

pub open spec fn archive_restore_failure_rule<T, E>(previous_failure: bool, addition: &Result<T, E>, failed: bool) -> bool {
    failed == (previous_failure || addition is Err)
}

pub open spec fn archive_restore_slot_rule(previous: &Option<Kind>, vacant: bool) -> bool {
    vacant == (previous is None)
}

pub open spec fn archive_restore_symlink_rule(target: Seq<u8>, allowed: bool) -> bool {
    allowed == (forall |i: int| 0 <= i < target.len() ==> #[trigger] target[i] != 0)
}

pub open spec fn archive_nested_path_rule(depth: usize, nested: bool) -> bool {
    !nested <==> depth == 0
}

pub open spec fn archive_finish_allowed_rule(failed: bool, allowed: bool) -> bool {
    !allowed == failed
}

pub open spec fn archive_file_placement_rule<Path>(first: Option<&Path>, result: ArchiveFilePlacement<'_, Path>) -> bool {
    match result {
        ArchiveFilePlacement::Create => first is None,
        ArchiveFilePlacement::Link(path) => first == Some(path),
    }
}

}

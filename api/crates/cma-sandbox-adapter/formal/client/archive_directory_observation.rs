use cma_sandbox_adapter::archive_source::{directory_observation::*, entry_policy::*, read_policy::*};
use vstd::prelude::*;

verus! {

pub fn check_anchor(target: &str) {
    let actual = archive_path_anchor(target);
    let linux = archive_path_anchor("linux");
    let macos = archive_path_anchor("macos");
    let unsupported = archive_path_anchor("elsewhere");
    assert((actual is DescriptorLink ==> target@ == "linux"@) && (actual is NativePath ==> target@ == "macos"@) && linux is DescriptorLink && macos is NativePath && unsupported is Unsupported); // checks archive_path_anchor_rule with archive_directory_observation::check_anchor in archive_directory_observation_boundaries
}

pub fn check_path_end(path: &[u8]) {
    let actual = archive_native_path_end(path);
    let first = archive_native_path_end(&[b'a', 0, b'b', 0]);
    let none = archive_native_path_end(&[b'a', b'b']);
    let ghost prefix_clear = match actual {
        Some(end) => forall |i: int| 0 <= i < end ==> #[trigger] path@[i] != 0,
        None => forall |i: int| 0 <= i < path@.len() ==> #[trigger] path@[i] != 0,
    };
    assert(prefix_clear && first == Some(1) && none is None); // checks archive_native_path_end_rule with archive_directory_observation::check_path_end in archive_directory_observation_boundaries
}

pub fn check_xattr_query(capacity: usize) {
    let actual = archive_xattr_query(capacity);
    let probe = archive_xattr_query(0);
    let read = archive_xattr_query(1);
    assert((actual ==> capacity == 0) && probe && !read); // checks archive_xattr_query_rule with archive_directory_observation::check_xattr_query in archive_directory_observation_boundaries
}

pub fn check_walk_part(name: &[u8]) {
    let named = archive_walk_part(ArchiveDirectoryPart::Name(name));
    let root = archive_walk_part(ArchiveDirectoryPart::Root);
    let unsupported = archive_walk_part(ArchiveDirectoryPart::Unsupported);
    assert(named == Ok(Some(name)) && root == Ok(None) && unsupported == Err(())); // checks archive_walk_part_rule with archive_directory_observation::check_walk_part in archive_directory_observation_boundaries
}

pub fn check_root() {
    let accepted = archive_root_is_admitted(Some(ArchiveDirectoryPart::Root));
    let missing = archive_root_is_admitted(None);
    let relative = archive_root_is_admitted(Some(ArchiveDirectoryPart::Name(b"relative")));
    assert(accepted && !missing && !relative); // checks archive_root_part_rule with archive_directory_observation::check_root in archive_directory_observation_boundaries
}

pub fn check_nested_path(depth: usize) {
    let actual = archive_nested_path(depth);
    let root = archive_nested_path(0);
    let child = archive_nested_path(1);
    assert((actual ==> depth != 0) && !root && child); // checks archive_nested_path_rule with archive_directory_observation::check_nested_path in archive_restore_entry_boundary
}

pub fn check_finish() {
    let before_failure = archive_finish_allowed(false);
    let after_failure = archive_finish_allowed(true);
    assert(before_failure && !after_failure); // checks archive_finish_allowed_rule with archive_directory_observation::check_finish in archive_restore_entry_boundary
}

pub fn check_file_placement(first: &u64) {
    let vacant = archive_file_placement::<u64>(None);
    let found = archive_file_placement(Some(first));
    let ghost same = match found {
        ArchiveFilePlacement::Link(path) => path == first,
        ArchiveFilePlacement::Create => false,
    };
    assert(vacant is Create && same); // checks archive_file_placement_rule with archive_directory_observation::check_file_placement in archive_restore_entry_boundary
}

pub fn check_buffer_room(position: usize, capacity: usize) {
    let actual = archive_buffer_has_room(position, capacity);
    let last = archive_buffer_has_room(15, 16);
    let full = archive_buffer_has_room(16, 16);
    assert((actual ==> position < capacity) && last && !full); // checks archive_buffer_room_rule with archive_directory_observation::check_buffer_room in archive_buffer_boundaries
}

pub fn check_buffer_read(position: usize, observed: usize, capacity: usize) {
    let actual = archive_buffer_read(position, observed, capacity);
    let eof = archive_buffer_read(16, 0, 16);
    let fill = archive_buffer_read(15, 1, 16);
    let excess = archive_buffer_read(15, 2, 16);
    let ghost within_cap = match actual {
        ArchiveBufferRead::Advance(next) => next <= capacity && position < next,
        _ => true,
    };
    let ghost exact = match fill {
        ArchiveBufferRead::Advance(16) => true,
        _ => false,
    };
    assert(within_cap && eof is Finished && exact && excess is Refuse); // checks archive_buffer_read_rule with archive_directory_observation::check_buffer_read in archive_buffer_boundaries
}

}

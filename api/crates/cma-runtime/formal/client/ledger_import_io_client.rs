use cma_runtime::enforcement::{matches_at, same_bytes};
use cma_runtime::ledger_import_io::import_dot_name;
use cma_runtime::ledger_import_io::{
    Identity, ImportComponent, import_bounded_private_file, import_component, import_directory_skips,
    import_hash_chunk, import_owned_file, import_private_file, import_private_mode,
    import_file_identity_matches, import_read_size_matches,
};
use cma_runtime::ledger_import_io::{
    ImportDirectoryStep, ImportNativePart, ImportOpen, ImportOpenFlags, import_absolute_path,
    import_directory_ended, import_directory_step, import_mount_flag, import_open_descriptor,
    import_open_flags, import_read_probe, import_read_progress,
};
use vstd::prelude::*;

verus! {

pub fn check_component() {
    proof {
        reveal_byteslit(b"a");
        reveal_byteslit(b"a\0");
        reveal_byteslit(b"a\0/");
        reveal_byteslit(b".");
        reveal_byteslit(b"..");
    }
    let valid: &[u8] = b"a";
    let with_nul: &[u8] = b"a\0";
    let both: &[u8] = b"a\0/";
    assert(valid@.len() == 1 && valid@[0] == b'a');
    assert(forall|i: int| 0 <= i < 1 ==> #[trigger] valid@[i] != b'/' && valid@[i] != 0);
    assert(with_nul@.len() == 2 && with_nul@[0] == b'a' && with_nul@[1] == 0);
    assert(forall|i: int| 0 <= i < 2 ==> #[trigger] with_nul@[i] != b'/');
    assert(exists|i: int| 0 <= i < 2 && #[trigger] with_nul@[i] == 0) by {
        assert(with_nul@[1] == 0);
    }
    assert(both@.len() == 3 && both@[2] == b'/');
    assert(!(forall|i: int| 0 <= i < 3 ==> #[trigger] both@[i] != b'/')) by {
        assert(both@[2] == b'/');
    }
    assert(b"."@[0] == b'.' && b".."@[0] == b'.');
    assert(!matches_at(valid@, b"."@, 0)) by {
        if matches_at(valid@, b"."@, 0) {
            assert(valid@[0int + 0int] == b"."@[0]);
        }
    };
    assert(!matches_at(with_nul@, b".."@, 0)) by {
        if matches_at(with_nul@, b".."@, 0) {
            assert(with_nul@[0int + 0int] == b".."@[0]);
        }
    };
    assert(!import_dot_name(valid@) && !import_dot_name(with_nul@));
    let accepted = import_component(valid);
    let nul = import_component(with_nul);
    let invalid = import_component(both);
    assert(accepted is Accepted && nul is NullByte && invalid is SingleNameRequired); // checks import_component_rule with ledger_import_io_client::check_component in ledger_import_io::path_component_reports_slash_before_nul
}

pub fn check_directory_skip() {
    proof {
        reveal_byteslit(b".");
        reveal_byteslit(b"..");
        reveal_byteslit(b".a");
    }
    let dot_name: &[u8] = b".";
    let parent_name: &[u8] = b"..";
    let retained_name: &[u8] = b".a";
    assert(same_bytes(dot_name@, b"."@) && same_bytes(parent_name@, b".."@));
    assert(retained_name@.len() == 2 && retained_name@[1] == b'a');
    assert(!same_bytes(retained_name@, b"."@));
    assert(!same_bytes(retained_name@, b".."@)) by {
        if same_bytes(retained_name@, b".."@) {
            assert(matches_at(retained_name@, b".."@, 0));
            assert(b".."@.len() == 2 && b".."@[1] == b'.');
            assert(retained_name@[0int + 1int] == b".."@[1]);
        }
    };
    let dot = import_directory_skips(dot_name);
    let parent = import_directory_skips(parent_name);
    let retained = import_directory_skips(retained_name);
    assert(dot && parent && !retained); // checks import_directory_skip_rule with ledger_import_io_client::check_directory_skip in ledger_import_io::enumeration_skips_only_dot_and_parent
}

pub fn check_owned_file() {
    let exact = import_owned_file(true, 17, 17, 7, 7);
    let oversize = import_owned_file(true, 18, 17, 7, 7);
    let wrong_uid = import_owned_file(true, 17, 17, 8, 7);
    let not_file = import_owned_file(false, 17, 17, 7, 7);
    assert(exact && !oversize && !wrong_uid && !not_file); // checks import_owned_file_rule with ledger_import_io_client::check_owned_file in ledger_import_io::owned_regular_reads_include_the_exact_byte_limit
}

pub fn check_private_mode() {
    assert(0o100600u32 & 0o077 == 0 && 0o100640u32 & 0o077 != 0) by (bit_vector);
    let private = import_private_mode(1, 0o100600);
    let shared = import_private_mode(1, 0o100640);
    let linked = import_private_mode(2, 0o100600);
    assert(private && !shared && !linked); // checks import_private_mode_rule with ledger_import_io_client::check_private_mode in ledger_import_io::private_files_have_one_link_and_no_shared_bits
}

pub fn check_sealed_mode() {
    assert(0o100400u32 & 0o777 == 0o400 && 0o100600u32 & 0o777 == 0o600) by (bit_vector);
    let sealed = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100400, links: 1, modified: (5, 6), changed: (7, 8) }.sealed_file();
    let writable = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100600, links: 1, modified: (5, 6), changed: (7, 8) }.sealed_file();
    let linked = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100400, links: 2, modified: (5, 6), changed: (7, 8) }.sealed_file();
    assert(sealed && !writable && !linked); // checks import_sealed_mode_rule with ledger_import_io_client::check_sealed_mode in ledger_import_io::sealed_files_are_owner_read_only
}

pub fn check_read_size(read: u64, expected: u64) {
    let exact = import_read_size_matches(17, 17);
    let short = import_read_size_matches(16, 17);
    let long = import_read_size_matches(18, 17);
    assert(exact && !short && !long); // checks import_read_size_rule with ledger_import_io_client::check_read_size in ledger_import_io::only_the_observed_read_size_matches
    let complete = import_read_size_matches(read, expected);
    assert(complete == (read == expected));
}

pub fn check_chunk(remaining: u64, buffer: u64) {
    let limited = import_hash_chunk(65_537, 65_536);
    let tail = import_hash_chunk(17, 65_536);
    assert(limited == 65_536 && tail == 17); // checks import_hash_chunk_rule with ledger_import_io_client::check_chunk in ledger_import_io::hash_chunk_fits_the_buffer_and_remaining_file
    let size = import_hash_chunk(remaining, buffer);
    assert(size <= remaining && size <= buffer);
}

pub fn check_private_file() {
    assert(0o600u32 & 0o077 == 0) by (bit_vector);
    let valid = import_private_file(true, 1, 0o600, 7, 7);
    let wrong_owner = import_private_file(true, 1, 0o600, 8, 7);
    let directory = import_private_file(false, 1, 0o600, 7, 7);
    assert(valid && !wrong_owner && !directory); // checks import_private_file_rule with ledger_import_io_client::check_private_file in ledger_import_io::private_file_identity_requires_its_observed_owner
}

pub fn check_bounded_private_file() {
    assert(0o600u32 & 0o077 == 0) by (bit_vector);
    let valid = import_bounded_private_file(true, 17, 17, 1, 0o600, 7, 7);
    let oversize = import_bounded_private_file(true, 18, 17, 1, 0o600, 7, 7);
    let linked = import_bounded_private_file(true, 17, 17, 2, 0o600, 7, 7);
    assert(valid && !oversize && !linked); // checks import_bounded_private_file_rule with ledger_import_io_client::check_bounded_private_file in ledger_import_io::bounded_private_admission_requires_size_and_custody
}


pub fn check_identity(retained: &Identity, observed: &Identity) {
    let exact = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100400, links: 1, modified: (5, 6), changed: (7, 8) };
    let altered = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100400, links: 1, modified: (5, 6), changed: (7, 9) };
    let same = import_file_identity_matches(&exact, &exact);
    let changed = import_file_identity_matches(&exact, &altered);
    assert(same && !changed); // checks import_file_identity_rule with ledger_import_io_client::check_identity in ledger_import_io::reopened_file_must_preserve_every_observed_field
    let accepted = import_file_identity_matches(retained, observed);
    assert(accepted ==> retained.device == observed.device && retained.inode == observed.inode
        && retained.bytes == observed.bytes && retained.mode == observed.mode
        && retained.links == observed.links && retained.modified == observed.modified
        && retained.changed == observed.changed);
}


pub fn check_absolute_path() {
    proof {
        reveal_byteslit(b"/");
        reveal_byteslit(b"relative");
        reveal_byteslit(b"");
    }
    let root: &[u8] = b"/";
    let relative: &[u8] = b"relative";
    let empty: &[u8] = b"";
    assert(root@.len() == 1 && root@[0] == b'/');
    assert(relative@.len() == 8 && relative@[0] == b'r' && empty@.len() == 0);
    let accepted = import_absolute_path(root);
    let refused = import_absolute_path(relative);
    let missing = import_absolute_path(empty);
    assert(accepted && !refused && !missing); // checks import_absolute_path_rule with ledger_import_io_client::check_absolute_path in ledger_import_io::directory_traversal_starts_only_at_an_absolute_root
}

pub fn check_directory_step() {
    let root = import_directory_step(ImportNativePart::<u8>::Root);
    let component = import_directory_step(ImportNativePart::Normal(17u8));
    let invalid = import_directory_step(ImportNativePart::<u8>::Other);
    assert(root is KeepRoot && component == ImportDirectoryStep::Open(17u8) && invalid is Refuse); // checks import_directory_step_rule with ledger_import_io_client::check_directory_step in ledger_import_io::directory_steps_preserve_the_original_normal_component
}

pub fn check_open_flags() {
    assert(((16i32 | 2i32 | 8i32) | 4i32 | 1i32) == 31i32) by (bit_vector);
    assert(((16i32 | 2i32) | 4i32 | 1i32) == 23i32) by (bit_vector);
    assert((16i32 | 4i32 | 1i32) == 21i32) by (bit_vector);
    let child = import_open_flags(ImportOpenFlags { read_only: 1, no_follow: 2, close_on_exec: 4, nonblocking: 8 }, ImportOpen::Child(16));
    let enumeration = import_open_flags(ImportOpenFlags { read_only: 1, no_follow: 2, close_on_exec: 4, nonblocking: 8 }, ImportOpen::Enumeration(16));
    assert(child == 31 && enumeration == 21); // checks import_open_flags_rule with ledger_import_io_client::check_open_flags in ledger_import_io::child_and_enumeration_keep_their_own_descriptor_flags
}

pub fn check_open_descriptor(fd: i32) {
    let zero = import_open_descriptor(0);
    let positive = import_open_descriptor(17);
    let negative = import_open_descriptor(-1);
    assert(zero == Some(0) && positive == Some(17) && negative.is_none()); // checks import_open_descriptor_rule with ledger_import_io_client::check_open_descriptor in ledger_import_io::descriptor_zero_is_valid_and_negative_values_are_failures
    let owned = import_open_descriptor(fd);
    assert(owned == if fd >= 0 { Some(fd) } else { None });
}

pub fn check_directory_end() {
    let normal = import_directory_ended(Some(0));
    let failed = import_directory_ended(Some(5));
    let missing = import_directory_ended(None);
    assert(normal && !failed && !missing); // checks import_directory_end_rule with ledger_import_io_client::check_directory_end in ledger_import_io::directory_eof_requires_explicit_zero_errno
}

pub fn check_mount_flag() {
    assert(0b1100u64 & 0b0100u64 != 0 && 0b1000u64 & 0b0100u64 == 0) by (bit_vector);
    let present = import_mount_flag(0b1100, 0b0100);
    let missing = import_mount_flag(0b1000, 0b0100);
    assert(present && !missing); // checks import_mount_flag_rule with ledger_import_io_client::check_mount_flag in ledger_import_io::read_only_requires_the_specific_native_mount_bit
}

pub fn check_read_probe(maximum: u64) {
    let exact = import_read_probe(4096);
    let overflow = import_read_probe(u64::MAX);
    assert(exact == Some(4097) && overflow.is_none()); // checks import_read_probe_rule with ledger_import_io_client::check_read_probe in ledger_import_io::read_probe_adds_exactly_one_byte
    let probe = import_read_probe(maximum);
    assert(probe.is_some() ==> probe.unwrap() as int == maximum as int + 1);
}

pub fn check_read_progress(remaining: u64, received: u64) {
    let partial = import_read_progress(7, 4);
    let complete = import_read_progress(7, 7);
    let eof = import_read_progress(7, 0);
    let oversize = import_read_progress(7, 8);
    assert(partial == Some(3) && complete == Some(0) && eof.is_none() && oversize.is_none()); // checks import_read_progress_rule with ledger_import_io_client::check_read_progress in ledger_import_io::read_progress_consumes_only_the_returned_bytes
    let next = import_read_progress(remaining, received);
    assert(next.is_some() ==> 0 < received <= remaining && next.unwrap() as int + received == remaining);
}

}

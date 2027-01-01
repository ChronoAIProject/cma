use cma_sandbox_adapter::archive_source::private_file_policy::archive_private_file_allowed;
use cma_sandbox_adapter::archive_source::private_file_policy::{
    archive_evidence_matches, archive_file_mode_allowed, archive_owner_size_allowed,
    archive_private_probe_length, archive_private_read_bound, archive_publication_parent_allowed,
};
use vstd::prelude::*;

verus! {

pub fn check_archive_file_mode(mode: u32) {
    let accepted = archive_file_mode_allowed(mode);
    assert((mode & 63 == 0) == (mode & 0o070 == 0 && mode & 0o007 == 0)) by (bit_vector);
    assert(accepted == (mode & 0o070 == 0 && mode & 0o007 == 0)); // checks archive_file_mode_rule with check_archive_file_mode in archive_private_file_checks_owner_modes_and_size
    let private = archive_file_mode_allowed(0o100600);
    let group_readable = archive_file_mode_allowed(0o100640);
    let other_executable = archive_file_mode_allowed(0o100601);
    assert(0o100600u32 & 63 == 0 && 0o100640u32 & 63 != 0 && 0o100601u32 & 63 != 0) by (compute);
    assert(private && !group_readable && !other_executable);
}

pub fn check_archive_owner_size(uid: u32, owner: u32, size: u64, limit: u64) {
    let accepted = archive_owner_size_allowed(uid, owner, size, limit);
    assert(!accepted == (uid != owner || limit < size)); // checks archive_owner_size_rule with check_archive_owner_size in archive_private_file_checks_owner_modes_and_size
    let exact = archive_owner_size_allowed(501, 501, 4096, 4096);
    let oversize = archive_owner_size_allowed(501, 501, 4097, 4096);
    let foreign = archive_owner_size_allowed(502, 501, 4096, 4096);
    assert(exact && !oversize && !foreign);
}

pub fn check_archive_publication_parent(uid: u32, owner: u32, mode: u32) {
    let accepted = archive_publication_parent_allowed(uid, owner, mode);
    assert((mode & 18 == 0) == (mode & 0o020 == 0 && mode & 0o002 == 0)) by (bit_vector);
    assert(accepted == (uid == owner && mode & 0o020 == 0 && mode & 0o002 == 0)); // checks archive_publication_parent_rule with check_archive_publication_parent in archive_private_file_checks_owner_modes_and_size
    let traversable = archive_publication_parent_allowed(501, 501, 0o40755);
    let group_writable = archive_publication_parent_allowed(501, 501, 0o40775);
    let other_writable = archive_publication_parent_allowed(501, 501, 0o40757);
    assert(0o40755u32 & 18 == 0 && 0o40775u32 & 18 != 0 && 0o40757u32 & 18 != 0) by (compute);
    assert(traversable && !group_writable && !other_writable);
}

pub fn check_archive_evidence_matches(existing: &[u8], proposed: &[u8]) {
    let same = archive_evidence_matches(existing, proposed);
    let ghost difference = existing@.len() != proposed@.len()
        || exists |i: int| 0 <= i < existing@.len() && i < proposed@.len()
            && #[trigger] existing@[i] != proposed@[i];
    assert(!same == difference) by { // checks archive_evidence_matches_rule with check_archive_evidence_matches in archive_evidence_reconciliation_requires_all_bytes
        if !difference {
            assert(existing@ =~= proposed@);
        }
    }
    let original_array = [0u8];
    let changed_array = [1u8];
    let longer_array = [0u8, 1u8];
    let original = original_array.as_slice();
    let changed = changed_array.as_slice();
    let longer = longer_array.as_slice();
    proof {
        assert(original@ =~= seq![0u8]);
        assert(changed@ =~= seq![1u8]);
        assert(longer@ =~= seq![0u8, 1u8]);
        assert(original@ != changed@) by {
            assert(original@[0] != changed@[0]);
        }
        assert(original@ != longer@) by {
            assert(original@.len() != longer@.len());
        }
    }
    let identical = archive_evidence_matches(original, original);
    assert(identical);
    let wrong_content = archive_evidence_matches(original, changed);
    assert(!wrong_content);
    let wrong_length = archive_evidence_matches(original, longer);
    assert(!wrong_length);
}

pub fn check_archive_private_read_bound(observed: usize, limit: usize) {
    let accepted = archive_private_read_bound(observed, limit);
    assert(!accepted == (limit < observed)); // checks archive_private_read_bound_rule with check_archive_private_read_bound in archive_private_read_checks_zero_exact_and_excess_bounds
    let empty = archive_private_read_bound(0, 0);
    let exact = archive_private_read_bound(7, 7);
    let excess = archive_private_read_bound(8, 7);
    assert(empty && exact && !excess);
}

pub fn check_archive_private_probe_length(limit: u64) {
    let probe = archive_private_probe_length(limit);
    let zero = archive_private_probe_length(0);
    let last = archive_private_probe_length(u64::MAX - 1);
    let overflow = archive_private_probe_length(u64::MAX);
    let ghost exact = match probe {
        Some(length) => length > limit && length as int - limit as int == 1,
        None => limit == u64::MAX,
    };
    assert(exact && zero == Some(1) && last == Some(u64::MAX) && overflow is None); // checks archive_private_probe_length_rule with check_archive_private_probe_length in archive_private_read_rejects_an_unrepresentable_probe
}

pub fn check_private_file_allowed(mode: u32, uid: u32, owner: u32, size: u64, limit: u64) {
    let allowed = archive_private_file_allowed(mode, uid, owner, size, limit);
    assert(allowed == (mode & 63 == 0 && uid == owner && size <= limit)); // checks archive_private_file_allowed_rule with archive_private_file::check_private_file_allowed in archive_core::archive_private_file_checks_owner_modes_and_size
}

}

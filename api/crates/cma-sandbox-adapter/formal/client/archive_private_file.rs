use cma_sandbox_adapter::archive_source::private_file_policy::{
    archive_file_mode_allowed, archive_owner_size_allowed, archive_publication_parent_allowed,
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

}

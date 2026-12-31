use cma_runtime::attachment_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_attachment_cleanup(named: AttachmentInode, owned: AttachmentInode, payload: &str) {
    let valid = attachment_cleanup((1, 9), (1, 9), "upload.txt");
    let other_inode = attachment_cleanup((1, 10), (1, 9), "upload.txt");
    let other_device = attachment_cleanup((2, 9), (1, 9), "upload.txt");
    assert(valid matches Some(names) && names@[0]@ == "upload.txt"@ && names@[1]@ == ".cma-upload.json"@ && other_inode is None && other_device is None); // checks attachment_cleanup_rule as attachment-cleanup with attachment_rules_client::check_attachment_cleanup in attachment_rules::attachment_cleanup_contract
    let selected = attachment_cleanup(named, owned, payload);
    assert(selected matches Some(names) ==> named.0 == owned.0 && named.1 == owned.1 && names@[0]@ == payload@);
}

pub fn check_attachment_regular(regular: bool, links: u64) {
    let accepted = attachment_regular(true, 1);
    let linked = attachment_regular(true, 2);
    let special = attachment_regular(false, 1);
    assert(accepted && !linked && !special); // checks attachment_regular_rule as attachment-regular with attachment_rules_client::check_attachment_regular in attachment_rules::attachment_regular_contract
    let chosen = attachment_regular(regular, links);
    assert(chosen ==> regular && links == 1);
}

pub fn check_attachment_length(size: u64, requested: u64) {
    let exact = attachment_length_matches(7, 7);
    let short = attachment_length_matches(6, 7);
    assert(exact && !short); // checks attachment_length_rule as attachment-length with attachment_rules_client::check_attachment_length in attachment_rules::attachment_length_contract
    let matched = attachment_length_matches(size, requested);
    assert(matched ==> size == requested);
}

pub fn check_attachment_chunk(remaining: u64, read: u64) {
    let last = attachment_chunk(8, 8);
    let ends = attachment_chunk(8, 0);
    let extra = attachment_chunk(8, 9);
    assert(last == AttachmentChunk::Read { remaining: 0 } && ends is End && extra is TooLong); // checks attachment_chunk_rule as attachment-chunk with attachment_rules_client::check_attachment_chunk in attachment_rules::attachment_chunk_contract
    let plan = attachment_chunk(remaining, read);
    assert(plan matches AttachmentChunk::Read { remaining: left } ==> 0 < read <= remaining && left < remaining);
}

pub fn check_attachment_complete(remaining: u64) {
    let complete = attachment_size_complete(0);
    let short = attachment_size_complete(1);
    assert(complete && !short); // checks attachment_size_complete_rule as attachment-size-complete with attachment_rules_client::check_attachment_complete in attachment_rules::attachment_size_complete_contract
    let accepted = attachment_size_complete(remaining);
    assert(accepted ==> remaining == 0);
}

pub fn check_attachment_digest(recomputed: &str, stored: &str) {
    let exact = attachment_digest_matches("0a", "0a");
    let other = attachment_digest_matches("0a", "0A");
    assert(exact && !other); // checks attachment_digest_rule as attachment-digest with attachment_rules_client::check_attachment_digest in attachment_rules::attachment_digest_contract
    let matched = attachment_digest_matches(recomputed, stored);
    assert(matched ==> recomputed@ == stored@);
}

pub fn check_attachment_staging_range(start: usize) {
    let continued = attachment_staging_range(64);
    let last = attachment_staging_range(usize::MAX - 64);
    let exhausted = attachment_staging_range(usize::MAX - 63);
    assert(continued == Some(128) && last == Some(usize::MAX) && exhausted is None); // checks attachment_staging_range_rule as attachment-staging-range with attachment_rules_client::check_attachment_staging_range in attachment_rules::attachment_staging_range_contract
    let range = attachment_staging_range(start);
    assert(range matches Some(end) ==> start < end && end - start == 64);
}

pub fn check_attachment_staging_suffix(attempt: usize) {
    let first = attachment_staging_suffix(0);
    let later = attachment_staging_suffix(1);
    assert(first is None && later == Some(1)); // checks attachment_staging_suffix_rule as attachment-staging-suffix with attachment_rules_client::check_attachment_staging_suffix in attachment_rules::attachment_staging_suffix_contract
    let name_suffix = attachment_staging_suffix(attempt);
    assert(name_suffix matches Some(index) ==> index > 0 && index == attempt);
}

pub fn check_attachment_mount_point(mount_point: Option<&str>) {
    let home = attachment_mount_point(Some("/home"));
    let nested = attachment_mount_point(Some("/home/cma"));
    let absent = attachment_mount_point(None);
    assert(home && !nested && !absent); // checks attachment_mount_point_rule as attachment-mount-point with attachment_rules_client::check_attachment_mount_point in attachment_rules::attachment_mount_point_contract
    let mounted = attachment_mount_point(mount_point);
    assert(mounted ==> (mount_point matches Some(path) && path@ == "/home"@));
}

pub fn check_attachment_fs_status(status: i64) {
    let complete = attachment_fs_success(0);
    let refused = attachment_fs_success(-1);
    assert(complete && !refused); // checks attachment_fs_status_rule as attachment-fs-status with attachment_rules_client::check_attachment_fs_status in attachment_rules::attachment_fs_status_contract
    let committed = attachment_fs_success(status);
    assert(committed ==> status == 0);
}


pub fn check_attachment_publication(observed: Result<(), (Option<i32>, u64)>) {
    let installed = attachment_publication::<u64>(Ok(()), 17, 39);
    let concurrent = attachment_publication(Err((Some(39), 5u64)), 17, 39);
    let missing_errno = attachment_publication(Err((None, 7u64)), 17, 39);
    assert(installed is SyncAndRead && concurrent is ReadConcurrent && (missing_errno matches AttachmentPublication::Refuse(error) && error == 7)); // checks attachment_publication_rule as attachment-publication with attachment_rules_client::check_attachment_publication in attachment_rules::attachment_publication_contract
    let plan = attachment_publication(observed, 17, 39);
    assert(plan matches AttachmentPublication::Refuse(error) ==> observed matches Err((_, original)) && error == original);
}

pub fn check_attachment_directory(observed: Result<u64, u32>) {
    let opened = attachment_existing_directory(Ok(17u64), 2);
    let absent = attachment_existing_directory::<u64>(Err(2), 2);
    let rejected = attachment_existing_directory::<u64>(Err(3), 2);
    assert((opened matches AttachmentDirectory::Open(value) && value == 17) && absent is Absent && rejected is Refuse); // checks attachment_directory_rule as attachment-directory with attachment_rules_client::check_attachment_directory in attachment_rules::attachment_directory_contract
    let plan = attachment_existing_directory(observed, 2);
    assert(plan matches AttachmentDirectory::Open(directory) ==> observed matches Ok(file) && file == directory);
}

pub fn check_attachment_stage_attempt(observed: Result<u64, (u32, u64)>) {
    let fresh = attachment_stage_attempt::<u64, u64>(Ok(17), 2);
    let occupied = attachment_stage_attempt::<u64, u64>(Err((2, 7)), 2);
    let failed = attachment_stage_attempt::<u64, u64>(Err((3, 7)), 2);
    assert((fresh matches AttachmentStagingAttempt::Use(value) && value == 17) && occupied is Continue && (failed matches AttachmentStagingAttempt::Refuse(error) && error == 7)); // checks attachment_stage_attempt_rule as attachment-attempt with attachment_rules_client::check_attachment_stage_attempt in attachment_rules::attachment_stage_attempt_contract
    let plan = attachment_stage_attempt(observed, 2);
    assert(plan is Continue ==> (observed matches Err((kind, _)) && kind == 2));
}

pub fn check_attachment_open_flags(requested: i32, no_follow: i32, close_on_exec: i32) {
    let complete = attachment_open_flags(1, 2, 4);
    let shared = attachment_open_flags(2, 2, 4);
    proof { assert(1i32 | (2i32 | 4i32) == 7 && 2i32 | (2i32 | 4i32) == 6) by (bit_vector); }
    assert(complete == 7 && shared == 6); // checks attachment_open_flags_rule as attachment-open-flags with attachment_rules_client::check_attachment_open_flags in attachment_rules::attachment_open_flags_contract
    let actual = attachment_open_flags(requested, no_follow, close_on_exec);
    proof {
        assert((requested | (no_follow | close_on_exec)) & no_follow == no_follow) by (bit_vector);
    }
    assert(actual & no_follow == no_follow);
}

pub fn check_attachment_open_descriptor(raw: i32) {
    let failed = attachment_open_descriptor(-1);
    let standard_input = attachment_open_descriptor(0);
    let ready = attachment_open_descriptor(19);
    assert(failed is None && standard_input == Some(0) && ready == Some(19)); // checks attachment_open_descriptor_rule as attachment-open-fd with attachment_rules_client::check_attachment_open_descriptor in attachment_rules::attachment_open_descriptor_contract
    let selected = attachment_open_descriptor(raw);
    assert(selected matches Some(fd) ==> fd == raw && fd != -1);
}

}

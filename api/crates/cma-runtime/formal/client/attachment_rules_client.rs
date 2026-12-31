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

}

use cma_runtime::skill_destination::*;
use cma_runtime::filesystem_rules::PathPart;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_resume_publication(published: bool, prepared: Option<bool>) {
    let result = resume_publication(published, prepared);
    let ok = resume_publication(false, Some(false));
    let no = resume_publication(false, Some(true));
    assert(ok && !no && (result <==> (published || (prepared is Some && !prepared->Some_0)))); // checks resume_publication_rule with skill_destination_client::check_resume_publication in skill_destination::skill_destination_boundaries
}

pub fn check_pending_record(regular: bool, links: u64) {
    let result = pending_record(regular, links);
    let ok = pending_record(true, 1);
    let no = pending_record(true, 2);
    assert(ok && !no && (result <==> (regular && 0 < links < 2))); // checks pending_record_rule with skill_destination_client::check_pending_record in skill_destination::skill_destination_boundaries
}

pub fn check_marker_conflict(fault: FileFault) {
    let result = marker_conflict(fault);
    let ok = marker_conflict(FileFault::Occupied);
    let no = marker_conflict(FileFault::Other);
    assert(ok && !no && (result <==> (fault is Occupied))); // checks marker_conflict_rule with skill_destination_client::check_marker_conflict in skill_destination::skill_destination_boundaries
}

pub fn check_pending_upgrade(upgrade: Option<u64>) {
    let result = pending_upgrade(upgrade);
    let ok = pending_upgrade(Some(0));
    let no = pending_upgrade(None);
    assert(ok && !no && (result <==> (upgrade is Some))); // checks pending_upgrade_rule with skill_destination_client::check_pending_upgrade in skill_destination::skill_destination_boundaries
}

pub fn check_commit_status(status: i64) {
    let result = commit_status(status);
    let ok = commit_status(0);
    let no = commit_status(-1);
    assert(ok && !no && (result <==> (-1 < status < 1))); // checks commit_status_rule with skill_destination_client::check_commit_status in skill_destination::skill_destination_boundaries
}

pub fn check_stage_sibling(target: Option<&[PathPart<'_>]>, stage: Option<&[PathPart<'_>]>) {
    let result = stage_sibling(target, stage);
    let ok = stage_sibling(Some(&[PathPart::Root]), Some(&[PathPart::Root]));
    let no = stage_sibling(None, Some(&[PathPart::Root]));
    assert(ok && !no && (result <==> (match (target, stage) { (Some(a), Some(b)) => a@.len() == b@.len() && cma_runtime::filesystem_rules::path_window(a@, 0, b@, 0, a@.len() as int), (None, None) => true, _ => false }))); // checks stage_sibling_rule with skill_destination_client::check_stage_sibling in skill_destination::skill_destination_boundaries
}

pub fn check_stage_absent(fault: FileFault) {
    let result = stage_absent(fault);
    let ok = stage_absent(FileFault::Absent);
    let no = stage_absent(FileFault::Other);
    assert(ok && !no && (result <==> (fault is Absent))); // checks stage_absent_rule with skill_destination_client::check_stage_absent in skill_destination::skill_destination_boundaries
}

pub fn check_stage_collision(fault: FileFault) {
    let result = stage_collision(fault);
    let ok = stage_collision(FileFault::Occupied);
    let no = stage_collision(FileFault::Absent);
    assert(ok && !no && (result <==> (fault is Occupied))); // checks stage_collision_rule with skill_destination_client::check_stage_collision in skill_destination::skill_destination_boundaries
}

pub fn check_probe_allowed(code: Option<&str>) {
    proof { reveal_strlit("file_not_found"); reveal_strlit("permission_denied"); }
    let result = probe_allowed(code);
    let ok = probe_allowed(Some("file_not_found"));
    let no = probe_allowed(Some("permission_denied"));
    assert(ok && !no && (result <==> (code is Some && code->Some_0@ == "file_not_found"@))); // checks probe_allowed_rule with skill_destination_client::check_probe_allowed in skill_destination::skill_destination_boundaries
}

pub fn check_stage_root_ready(failure: Option<FileFault>) {
    let result = stage_root_ready(failure);
    let ok = stage_root_ready(None);
    let no = stage_root_ready(Some(FileFault::Other));
    assert(ok && !no && (result <==> (failure is None || failure->Some_0 is Occupied))); // checks stage_root_ready_rule with skill_destination_client::check_stage_root_ready in skill_destination::skill_destination_boundaries
}

pub fn check_open_directory(mode: u32, mask: u32, directory: u32) {
    assert(0o40755u32 & 0o170000u32 == 0o40000u32 && 0o120777u32 & 0o170000u32 == 0o120000u32) by(bit_vector);
    let result = open_directory(mode, mask, directory);
    let ok = open_directory(0o40755, 0o170000, 0o40000);
    let no = open_directory(0o120777, 0o170000, 0o40000);
    assert(ok && !no && (result <==> ((mode & mask) == directory))); // checks open_directory_rule with skill_destination_client::check_open_directory in skill_destination::skill_destination_boundaries
}

pub fn check_marker_expected(receipt: Option<()>, observed: Option<&str>) {
    let result = marker_expected(receipt, observed);
    let ok = marker_expected(Some(()), Some("marker"));
    let no = marker_expected(Some(()), None);
    assert(ok && !no && (result <==> (receipt is Some ==> observed is Some))); // checks marker_expected_rule with skill_destination_client::check_marker_expected in skill_destination::skill_destination_boundaries
}

pub fn check_held_child(observed: (u64, u64), opened: (u64, u64)) {
    let result = held_child(observed, opened);
    let ok = held_child((7,8), (7,8));
    let no = held_child((7,8), (6,8));
    assert(ok && !no && (result <==> (observed.0 == opened.0 && observed.1 == opened.1))); // checks held_child_rule with skill_destination_client::check_held_child in skill_destination::skill_destination_boundaries
}

pub fn check_archive_flags(directory: bool, read: i32, flag: i32) {
    assert(0i32 | 32i32 == 32i32) by(bit_vector);
    let result = archive_flags(directory, read, flag);
    let ok = archive_flags(true, 0, 32);
    let no = archive_flags(false, 0, 32);
    assert(ok == 32i32 && no == 0i32 && ((!directory ==> result == read) && (directory ==> result == (read | flag)))); // checks archive_flags_rule with skill_destination_client::check_archive_flags in skill_destination::skill_destination_boundaries
}
}

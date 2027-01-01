use cma_runtime::skill_custody::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_same_device(source: u64, destination: u64) {
    let result = same_device(source, destination);
    let cross = same_device(1, 2);
    let local = same_device(1, 1);
    assert(!cross && local && (result == (destination == source))); // checks same_device_rule with skill_custody_client::check_same_device in skill_custody::directory_custody_boundaries
}

pub fn check_volume_directory(root_dir: bool, entry_dir: bool, root_dev: u64, entry_dev: u64) {
    let result = volume_directory(root_dir, entry_dir, root_dev, entry_dev);
    let link = volume_directory(false, true, 7, 7);
    let local = volume_directory(true, true, 7, 7);
    assert(!link && local && (result ==> root_dir && entry_dir && root_dev == entry_dev)); // checks volume_directory_rule with skill_custody_client::check_volume_directory in skill_custody::directory_custody_boundaries
}

pub fn check_recorded_inode(saved: u64, current: u64) {
    let result = recorded_inode(saved, current);
    let stale = recorded_inode(9, 10);
    let held = recorded_inode(9, 9);
    assert(!stale && held && (result == (current == saved))); // checks recorded_inode_rule with skill_custody_client::check_recorded_inode in skill_custody::directory_custody_boundaries
}

pub fn check_held_directory(current: (u64,u64), held: (u64,u64)) {
    let result = held_directory(current, held);
    let foreign = held_directory((2, 9), (1, 9));
    let own = held_directory((1, 9), (1, 9));
    assert(!foreign && own && (result ==> current.0 == held.0 && current.1 == held.1)); // checks held_directory_rule with skill_custody_client::check_held_directory in skill_custody::directory_custody_boundaries
}

pub fn check_isolation_intact(observed: Option<(u64,u64)>, original: (u64,u64)) {
    let result = isolation_intact(observed, original);
    let gone = isolation_intact(None, (1, 5));
    let moved = isolation_intact(Some((1, 5)), (1, 5));
    assert(!gone && moved && (result ==> observed is Some && observed->Some_0 == original)); // checks isolation_intact_rule with skill_custody_client::check_isolation_intact in skill_custody::directory_custody_boundaries
}

pub fn check_pending_displacement(record: Option<(bool,Option<(u64,u64)>)>) {
    let result = pending_displacement(record);
    let settled = pending_displacement(Some((true, Some((1, 2)))));
    let waiting = pending_displacement(Some((false, Some((1, 2)))));
    let legacy = pending_displacement(None);
    assert(settled == (true, None) && waiting == (true, Some((1u64, 2u64))) && legacy == (false, None) && (result.1 is Some ==> result.0 && record is Some && !record->Some_0.0)); // checks pending_displacement_rule with skill_custody_client::check_pending_displacement in skill_custody::directory_custody_boundaries
}

pub fn check_exchange_owned(observation: Option<(u64, u64)>) {
    let result = exchange_owned(observation);
    let missing = exchange_owned(None);
    let owned = exchange_owned(Some((2, 2)));
    assert(owned && !missing && (result ==> observation is Some && observation->Some_0.0 == observation->Some_0.1)); // checks exchange_owned_rule with skill_custody_client::check_exchange_owned in skill_custody::directory_custody_boundaries
}

pub fn check_state_volume(entry: &str) {
    let result = state_volume(entry);
    let scratch = state_volume("extract");
    let candidate = state_volume("candidate");
    proof { reveal_strlit("extract"); reveal_strlit("candidate"); }
    assert(scratch && !candidate && (result ==> entry@ == "extract"@)); // checks state_volume_rule with skill_custody_client::check_state_volume in skill_custody::directory_custody_boundaries
}

pub fn check_allocation_name(saved: &str, requested: &str) {
    let result = allocation_name(saved, requested);
    let found = allocation_name("new", "new");
    let other = allocation_name("new", "New");
    proof { reveal_strlit("new"); reveal_strlit("New"); }
    assert(found && !other && (result == (saved@ == requested@))); // checks allocation_name_rule with skill_custody_client::check_allocation_name in skill_custody::directory_custody_boundaries
}

pub fn check_vacant_directory(entries: usize) {
    let result = vacant_directory(entries);
    let vacant = vacant_directory(0);
    let occupied = vacant_directory(1);
    assert(vacant && !occupied && (result ==> entries == 0)); // checks vacant_directory_rule with skill_custody_client::check_vacant_directory in skill_custody::directory_custody_boundaries
}

pub fn check_stage_record(regular: bool, links: u64, length: u64) {
    let result = stage_record(regular, links, length);
    let limit = stage_record(true, 1, 1024);
    let over = stage_record(true, 1, 1025);
    assert(limit && !over && (result ==> regular && links == 1 && length <= 1024)); // checks stage_record_rule with skill_custody_client::check_stage_record in skill_custody::directory_custody_boundaries
}

pub fn check_receipt_file(regular: bool, links: u64, length: u64) {
    let result = receipt_file(regular, links, length);
    let limit = receipt_file(true, 1, 4096);
    let linked = receipt_file(true, 2, 1);
    assert(limit && !linked && (result ==> regular && links == 1 && length <= 4096)); // checks receipt_file_rule with skill_custody_client::check_receipt_file in skill_custody::directory_custody_boundaries
}

pub fn check_receipt_read(length: usize) {
    let result = receipt_read(length);
    let limit = receipt_read(4096);
    let grown = receipt_read(4097);
    assert(limit && !grown && (result == (length <= 4096))); // checks receipt_read_rule with skill_custody_client::check_receipt_read in skill_custody::directory_custody_boundaries
}

pub fn check_missing_entry(code: &str) {
    let result = missing_entry(code);
    let absent = missing_entry("file_not_found");
    let denied = missing_entry("permission_denied");
    proof { reveal_strlit("file_not_found"); reveal_strlit("permission_denied"); }
    assert(absent && !denied && (result ==> code@ == "file_not_found"@)); // checks missing_entry_rule with skill_custody_client::check_missing_entry in skill_custody::directory_custody_boundaries
}

}

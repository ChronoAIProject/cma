use cma_runtime::persistent_home_rules::{
    fresh_home_binding, home_directory, home_initial_writer, home_read_step, HomeDirectoryAction, HomeDirectoryObservation,
    home_binding_publish, home_binding_read_limit, home_binding_retry, home_binding_size,
    home_binding_suffix, home_generation_matches, home_initial_entry, home_inventory_index_fits,
    home_link_action, home_record_metadata, home_temporary_name, HomeBindingPublish,
    HomeBindingRecord, HomeLinkAction, HomeLinkResult,
};
use cma_runtime::enforcement::{matches_at, same_bytes};
use vstd::prelude::*;

verus! {

pub fn check_home_binding_retry() {
    let expected = HomeBindingRecord { version: 2, sandbox: b"s", home: b"h", generation: 3, restore: Some((b"d", false)) };
    let same = HomeBindingRecord { version: 2, sandbox: b"s", home: b"h", generation: 3, restore: Some((b"d", false)) };
    let changed = HomeBindingRecord { version: 2, sandbox: b"s", home: b"h", generation: 3, restore: Some((b"d", true)) };
    let other = HomeBindingRecord { version: 2, sandbox: b"s", home: b"h", generation: 3, restore: Some((b"dd", false)) };
    let admitted = home_binding_retry(Some(same), expected);
    let expected = HomeBindingRecord { version: 2, sandbox: b"s", home: b"h", generation: 3, restore: Some((b"d", false)) };
    let changed = home_binding_retry(Some(changed), expected);
    let expected = HomeBindingRecord { version: 2, sandbox: b"s", home: b"h", generation: 3, restore: Some((b"d", false)) };
    let other = home_binding_retry(Some(other), expected);
    assert(admitted && !changed && !other); // checks home_binding_retry_rule with persistent_home_rules_client::check_home_binding_retry in persistent_home_rules::initial_retry_requires_the_entire_decoded_binding
}

pub fn check_home_binding_publish() {
    let initial = home_binding_publish(true, 2u8, 3u8);
    let advance = home_binding_publish(false, 2u8, 3u8);
    assert(initial == HomeBindingPublish::Link(2u8, 3u8) && advance == HomeBindingPublish::Replace(2u8, 3u8)); // checks home_binding_publish_rule with persistent_home_rules_client::check_home_binding_publish in persistent_home_rules::initial_publication_cannot_replace_the_binding
}

pub fn check_home_link_action() {
    let published = home_link_action(HomeLinkResult::<u8>::Published);
    let exists = home_link_action(HomeLinkResult::Exists(17u8));
    let failed = home_link_action(HomeLinkResult::Failed(31u8));
    assert(published is RemoveStage && exists == HomeLinkAction::InspectBinding(17u8) && failed == HomeLinkAction::Refuse(31u8)); // checks home_link_action_rule with persistent_home_rules_client::check_home_link_action in persistent_home_rules::only_an_existing_binding_permits_readback
}

pub fn check_home_binding_suffix() {
    let intended = b"abc".as_slice();
    let (staged, _) = intended.split_at(2);
    assert(intended@.len() == 3 && staged@.len() == 2);
    assert(staged@ =~= intended@.subrange(0, 2));
    assert forall |i: int| 0 <= i < staged@.len()
        implies #[trigger] intended@[i] == staged@[i] by {};
    assert(matches_at(intended@, staged@, 0));
    assert(!matches_at(staged@, intended@, 0));
    assert(matches_at(intended@, intended@, 0));
    let prefix = home_binding_suffix(intended, staged);
    let longer = home_binding_suffix(staged, intended);
    let full = home_binding_suffix(intended, intended);
    assert(prefix == Some(2usize) && longer.is_none() && full == Some(3usize)); // checks home_binding_suffix_rule with persistent_home_rules_client::check_home_binding_suffix in persistent_home_rules::staging_continues_at_the_exact_prefix_boundary
}

pub fn check_home_binding_size() {
    let limit = home_binding_size(4096);
    let exceeds = home_binding_size(4097);
    assert(limit && !exceeds); // checks home_binding_size_rule with persistent_home_rules_client::check_home_binding_size in persistent_home_rules::home_binding_size_has_an_inclusive_limit
}

pub fn check_home_generation() {
    let current = home_generation_matches(7, 7);
    let old = home_generation_matches(6, 7);
    let future = home_generation_matches(8, 7);
    assert(current && !old && !future); // checks home_generation_rule with persistent_home_rules_client::check_home_generation in persistent_home_rules::only_the_exact_generation_owns_the_home
}

pub fn check_home_temporary() {
    let name = b"binding.json".as_slice();
    let invalid = b".home-a.tmp".as_slice();
    assert(same_bytes(name@, b"binding.json"@));
    assert(invalid@.len() == 11 && name@.len() == 12);
    assert(!same_bytes(invalid@, b"binding.json"@));
    let canonical = home_temporary_name(Some(name));
    let unencoded = home_temporary_name(None);
    let short = home_temporary_name(Some(invalid));
    assert(canonical is Canonical && unencoded is InvalidEncoding && short is Unknown); // checks home_temporary_rule with persistent_home_rules_client::check_home_temporary in persistent_home_rules::staged_inventory_keeps_the_canonical_binding
}

pub fn check_home_inventory_count() {
    let last = home_inventory_index_fits(31);
    let over = home_inventory_index_fits(32);
    assert(last && !over); // checks home_inventory_count_rule with persistent_home_rules_client::check_home_inventory_count in persistent_home_rules::inventory_checks_only_the_first_32_entries
}

pub fn check_home_initial_entry() {
    let writer = home_initial_entry(b"workspace-removal-writer-v1.lock");
    let directory = home_initial_entry(b"home-binding");
    let other = home_initial_entry(b"foreign");
    assert(writer is Writer && directory is Directory && other is Occupied); // checks home_initial_entry_rule with persistent_home_rules_client::check_home_initial_entry in persistent_home_rules::initial_inventory_refuses_unrecognized_directories
}

pub fn check_home_record_metadata() {
    let ordinary = home_record_metadata(true, false, 4096);
    let symlink = home_record_metadata(true, true, 4096);
    let directory = home_record_metadata(false, false, 4096);
    let oversize = home_record_metadata(true, false, 4097);
    assert(ordinary && !symlink && !directory && !oversize); // checks home_record_metadata_rule with persistent_home_rules_client::check_home_record_metadata in persistent_home_rules::binding_metadata_requires_a_bounded_regular_file
}

pub fn check_home_binding_read_limit() {
    let limit = home_binding_read_limit();
    assert(limit == 4097); // checks home_binding_read_limit_rule with persistent_home_rules_client::check_home_binding_read_limit in persistent_home_rules::binding_read_detects_the_first_overflow_byte
}

pub fn check_home_directory() {
    let directory = home_directory(HomeDirectoryObservation::<u8>::Found { directory: true, symlink: false });
    let link = home_directory(HomeDirectoryObservation::<u8>::Found { directory: true, symlink: true });
    let missing = home_directory(HomeDirectoryObservation::<u8>::Missing);
    let failed = home_directory(HomeDirectoryObservation::Failed(17u8));
    assert(directory is Read && link is Invalid && missing is Absent && failed == HomeDirectoryAction::Failed(17u8)); // checks home_directory_rule with persistent_home_rules_client::check_home_directory in persistent_home_rules::only_real_home_directories_can_be_read
}

pub fn check_home_read_step() {
    let root = home_read_step(true, true);
    let directory = home_read_step(false, true);
    let absent = home_read_step(true, false);
    assert(root is InspectDirectory && directory is ReadBinding && absent is Absent); // checks home_read_step_rule with persistent_home_rules_client::check_home_read_step in persistent_home_rules::home_read_checks_the_state_root_first
}

pub fn check_home_initial_writer() {
    let empty = home_initial_writer(true, false, 0);
    let occupied = home_initial_writer(true, false, 1);
    let symlink = home_initial_writer(true, true, 0);
    assert(empty && !occupied && !symlink); // checks home_initial_writer_rule with persistent_home_rules_client::check_home_initial_writer in persistent_home_rules::initial_home_recognizes_only_the_empty_writer_lock
}

pub fn check_fresh_home_binding() {
    let binding = fresh_home_binding::<_, _, u8>(2u8, 3u8, 4);
    assert(binding.version == 2 && binding.sandbox == 2 && binding.home == 3 && binding.generation == 4 && binding.restore.is_none()); // checks fresh_home_binding_rule with persistent_home_rules_client::check_fresh_home_binding in persistent_home_rules::fresh_binding_retains_identity_without_restore
}

}

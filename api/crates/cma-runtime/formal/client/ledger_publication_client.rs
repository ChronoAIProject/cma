use cma_runtime::ledger_publication::{
    conversion_intent_paths, conversion_manifest, conversion_recovery, observed_publication_entry,
    publication_barrier,
    publication_consumption, publication_descriptor_matches, publication_digest,
    publication_entry, publication_layout, ConversionRecovery, PublicationDescriptor, PublicationEntry, PublicationStep,
};
use cma_runtime::enforcement::same_bytes;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_publication_layout() {
    let staged = publication_layout(true, false, false, 2u8, 4);
    let committed = publication_layout(false, true, true, 2u8, 4);
    let uncommitted = publication_layout(false, false, true, 2u8, 4);
    let two = publication_layout(true, false, true, 2u8, 4);
    let premature = publication_layout(true, true, false, 2u8, 4);
    assert(staged == PublicationStep::InspectTemporary(2u8) && committed == PublicationStep::InspectTemporary(4u8) && uncommitted == PublicationStep::InspectDatabase(4u8) && two is Hold && premature is Hold); // checks publication_layout_rule with ledger_publication_client::check_publication_layout in ledger_publication::one_existing_database_selects_the_original_manifest_observation
}

pub fn check_publication_entry() {
    let absent = publication_entry(&[0xff], &[]);
    assert(!absent); // checks publication_entry_rule with ledger_publication_client::check_publication_entry in ledger_publication::publication_entry_requires_a_literal_allowed_name
    let literal = "mutation-authority";
    let allowed_names: &[&str] = &[literal];
    let observed = literal.as_bytes();
    let admitted = publication_entry(observed, allowed_names);
    assert(allowed_names@.len() == 1);
    assert(allowed_names@[0] == literal);
    assert(observed@ == literal.spec_bytes());
    assert(exists |i: int| 0 <= i < allowed_names@.len()
        && same_bytes(observed@, #[trigger] allowed_names@[i].spec_bytes()));
    assert(admitted);
}

pub fn check_publication_consumption() {
    let original = publication_consumption(32u8, &[1, 2], &[1, 2]);
    let prefix = publication_consumption(32u8, &[1], &[1, 2]);
    assert(original == Some(32u8) && prefix.is_none()); // checks publication_consumption_rule with ledger_publication_client::check_publication_consumption in ledger_publication::consumption_requires_original_intent_bytes
}

pub fn check_conversion_manifest() {
    let target = [1u8, 2];
    let exact = conversion_manifest(&target, &target);
    let empty_prefix = conversion_manifest(&[], &target);
    let foreign = conversion_manifest(&[1, 2, 3], &target);
    assert(exact is Keep && empty_prefix is RestorePrefix && foreign is Hold); // checks conversion_manifest_rule with ledger_publication_client::check_conversion_manifest in ledger_publication::conversion_restores_only_a_strict_prefix
}

pub fn check_publication_barrier() {
    let existing = publication_barrier(true, false);
    let missing_committed = publication_barrier(false, true);
    let missing_pending = publication_barrier(false, false);
    assert(existing is VerifyExisting && missing_committed is HoldMissing && missing_pending is AwaitPublication); // checks publication_barrier_rule with ledger_publication_client::check_publication_barrier in ledger_publication::committed_publication_requires_every_barrier
}

pub fn check_publication_digest() {
    let historical = publication_digest(None, None);
    let exact = publication_digest(Some(&[1, 2]), Some(&[1, 2]));
    let prefix = publication_digest(Some(&[1, 2]), Some(&[1]));
    let missing = publication_digest(Some(&[1, 2]), None);
    assert(historical && exact && !prefix && !missing); // checks publication_digest_rule with ledger_publication_client::check_publication_digest in ledger_publication::retained_digest_requires_exact_readback
}

pub fn check_conversion_recovery() {
    let observed = [1u8];
    let target = [2u8, 3];
    let observed = observed.as_slice();
    let target = target.as_slice();
    assert(observed@.len() == 1 && target@.len() == 2);
    assert(!same_bytes(observed@, target@));
    assert(same_bytes(target@, target@));
    let pending = conversion_recovery(false, true, true, 1u8, 2, 3, observed, target);
    let stable = conversion_recovery(true, false, true, 1u8, 2, 3, target, target);
    let duplicate = conversion_recovery(true, true, true, 1u8, 2, 3, observed, target);
    assert((match pending { ConversionRecovery::VerifyPredecessor(paths) => paths.source == 3 && paths.target == 2 && paths.retire_source_to == Some(1) && paths.publish_target_to == Some(3), _ => false }) && stable is InspectTemporary && duplicate is Hold); // checks conversion_recovery_rule with ledger_publication_client::check_conversion_recovery in ledger_publication::conversion_recovers_only_the_three_original_layouts
}

pub fn check_conversion_intent_paths() {
    let vacant = conversion_intent_paths(false, 5u8, 7u8);
    let occupied = conversion_intent_paths(true, 5u8, 7u8);
    assert(vacant == Some((5u8, 7u8)) && occupied.is_none()); // checks conversion_intent_paths_rule with ledger_publication_client::check_conversion_intent_paths in ledger_publication::published_conversion_intent_cannot_be_replaced
}

pub fn check_publication_descriptor() {
    let original = PublicationDescriptor {
        version: 4u8, store: &[1u8], sandbox: &[2u8], home: &[3u8],
        state_root: Vec::new(), home_root: Vec::new(), transfer_root: Vec::new(),
        born: 5u64, admission: &[6u8], pages: 7u32, predecessor: Some((4u64, &[8u8])),
    };
    let different = PublicationDescriptor {
        version: 4u8, store: &[1u8], sandbox: &[2u8], home: &[3u8],
        state_root: Vec::new(), home_root: Vec::new(), transfer_root: Vec::new(),
        born: 5u64, admission: &[6u8], pages: 7u32, predecessor: Some((4u64, &[9u8])),
    };
    let same = publication_descriptor_matches(&original, &original);
    let admitted = publication_descriptor_matches(&original, &different);
    assert(same && !admitted); // checks publication_descriptor_rule with ledger_publication_client::check_publication_descriptor in ledger_publication::publication_descriptor_requires_the_original_predecessor
}

pub fn check_observed_publication_entry() {
    let existing = observed_publication_entry(true, 3u8);
    let missing = observed_publication_entry(false, 7u8);
    assert(existing == PublicationEntry::Existing(3u8) && missing == PublicationEntry::Missing(7u8)); // checks observed_publication_entry_rule with ledger_publication_client::check_observed_publication_entry in ledger_publication::publication_preserves_the_observed_entry_path
}

}

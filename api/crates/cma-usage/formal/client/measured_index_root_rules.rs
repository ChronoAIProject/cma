use cma_usage::measured_index_root_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_select_generation() {
    let legacy = measured_index_select_generation(Some(17), Some(1));
    let sharded = measured_index_select_generation(Some(29), Some(2));
    let negative = measured_index_select_generation(Some(-1), Some(1));
    let unsupported = measured_index_select_generation(Some(17), Some(3));
    let absent = measured_index_select_generation(None, Some(1));
    assert((legacy matches IndexedGenerationRead::Legacy(generation) && generation == 17u64) // checks measured_index_select_generation_rule as measured_index_select_generation with measured_index_root_rules::check_select_generation in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
        && (sharded matches IndexedGenerationRead::Sharded(generation) && generation == 29u64)
        && negative is Corrupt && unsupported is Corrupt && absent is Corrupt);
}

pub fn check_same_epoch() {
    let valid = measured_index_same_epoch(3, 3, "floor-a", "floor-a");
    let other_writer = measured_index_same_epoch(3, 3, "floor-a", "floor-b");
    let other_generation = measured_index_same_epoch(3, 4, "floor-a", "floor-a");
    proof {
        reveal_strlit("floor-a");
        reveal_strlit("floor-b");
    }
    assert(valid && !other_writer && !other_generation); // checks measured_index_same_epoch_rule as measured_index_same_epoch with measured_index_root_rules::check_same_epoch in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
}

pub fn check_ready_generation() {
    let ready = measured_index_ready_generation(32, true);
    let building = measured_index_ready_generation(32, false);
    assert(ready == Some(32u64) && building.is_none()); // checks measured_index_ready_generation_rule as measured_index_ready_generation with measured_index_root_rules::check_ready_generation in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
}

pub fn check_legacy_root() {
    let legacy = measured_index_legacy_root(IndexedStoredRoot::<u8, u32>::Legacy(7));
    let sharded = measured_index_legacy_root(IndexedStoredRoot::<u8, u32>::Sharded(12));
    assert(legacy == Some(7u8) && sharded.is_none()); // checks measured_index_legacy_root_rule as measured_index_legacy_root with measured_index_root_rules::check_legacy_root in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
}

pub fn check_manifest_read() {
    let current = measured_index_manifest_read(Some(41u32), Some("parent"));
    let absent = measured_index_manifest_read::<u32>(None, None);
    let unregistered = measured_index_manifest_read(Some(42u32), None);
    let missing = measured_index_manifest_read::<u32>(None, Some("parent"));
    assert((current matches IndexedManifestRead::Open { row, digest } && row == 41u32 && digest@ == "parent"@) // checks measured_index_manifest_read_rule as measured_index_manifest_read with measured_index_root_rules::check_manifest_read in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
        && absent is Empty && unregistered is Corrupt && missing is Corrupt);
}

pub fn check_manifest_write() {
    let replace = measured_index_manifest_write("manifest", 3, 2, Some("previous"));
    let insert = measured_index_manifest_write("manifest", 3, 2, None);
    assert((replace matches IndexedManifestWrite::Replace { id, generation, version, previous } // checks measured_index_manifest_write_rule as measured_index_manifest_write with measured_index_root_rules::check_manifest_write in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
        && id@ == "manifest"@ && generation == 3u64 && version == 2i64 && previous@ == "previous"@)
        && insert is Insert);
}

pub fn check_root_exists() {
    let some = measured_index_root_exists(Some(&7u8));
    let none = measured_index_root_exists::<u8>(None);
    assert(some && !none); // checks measured_index_root_exists_rule as measured_index_root_exists with measured_index_root_rules::check_root_exists in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
}

pub fn check_root_error() {
    let store = measured_index_root_error(Some(13u8), 7u8);
    let driver = measured_index_root_error(None, 7u8);
    assert(store == 13u8 && driver == 7u8); // checks measured_index_root_error_rule as measured_index_root_error with measured_index_root_rules::check_root_error in measured_index_boundary::generation_decoder_and_manifest_authority_use_retained_inputs
}
}

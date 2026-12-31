use cma_core_store::home_backups::codec_rules::*;
use vstd::prelude::*;

verus! {

fn check_home_backup_version(version: i32) {
    let matches = home_backup_version_matches(version);
    let current = home_backup_version_matches(1);
    let future = home_backup_version_matches(2);
    assert((matches ==> version == 1) && current && !future); // checks home_backup_version_rule with check_home_backup_version in home_backup_codec::record_version_requires_the_historical_bson_width
}

fn check_home_backup_id(record_id: &str, envelope_id: &str) {
    proof {
        reveal_strlit("sbx_fixture");
        reveal_strlit("sbx_other");
    }
    let matches = home_backup_id_matches(record_id, envelope_id);
    let exact = home_backup_id_matches("sbx_fixture", "sbx_fixture");
    let foreign = home_backup_id_matches("sbx_fixture", "sbx_other");
    assert((matches ==> record_id@ == envelope_id@) && exact && !foreign); // checks home_backup_id_rule with check_home_backup_id in home_backup_codec::record_requires_the_exact_envelope_identity
}

fn check_home_backup_envelope_count(observed: usize, encoded: usize) {
    let matches = home_backup_envelope_count_matches(observed, encoded);
    let exact = home_backup_envelope_count_matches(8, 8);
    let missing = home_backup_envelope_count_matches(7, 8);
    let extra = home_backup_envelope_count_matches(9, 8);
    assert((matches ==> observed == encoded) && exact && !missing && !extra); // checks home_backup_envelope_count_rule with check_home_backup_envelope_count in home_backup_codec::exact_envelope_rejects_changed_record_fields
}

fn check_home_backup_restore_pins(value: i64) {
    let pins = home_backup_restore_pins(value);
    let maximum = home_backup_restore_pins(4_294_967_295);
    let overflow = home_backup_restore_pins(4_294_967_296);
    let negative = home_backup_restore_pins(-1);
    assert((pins is Some ==> pins->Some_0 as int == value as int) && maximum == Some(u32::MAX) && overflow is None && negative is None); // checks home_backup_restore_pins_rule with check_home_backup_restore_pins in home_backup_codec::restore_pins_preserve_exact_unsigned_width
}

}

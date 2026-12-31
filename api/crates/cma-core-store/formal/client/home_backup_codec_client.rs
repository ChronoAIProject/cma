use cma_core_store::home_backups::codec_rules::*;
use cma_sandbox_domain::home_backup::HomeBackupError;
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

fn check_home_backup_envelope(observed: usize, encoded: usize, fields: &[Option<bool>]) {
    let matches = home_backup_envelope_matches(observed, encoded, fields);
    let exact = home_backup_envelope_matches(2, 2, &[Some(true), Some(true)]);
    let missing_key = home_backup_envelope_matches(2, 2, &[Some(true), None]);
    let wrong_value = home_backup_envelope_matches(2, 2, &[Some(true), Some(false)]);
    let extra = home_backup_envelope_matches(3, 2, &[Some(true), Some(true)]);
    let missing_lookup = home_backup_envelope_matches(2, 2, &[Some(true)]);
    assert((matches ==> observed == encoded && fields@.len() == encoded) && exact && !missing_key && !wrong_value && !extra && !missing_lookup); // checks home_backup_envelope_rule with check_home_backup_envelope in home_backup_codec::exact_envelope_rejects_changed_record_fields
}

fn check_home_backup_restore_pins(value: i64) {
    let pins = home_backup_restore_pins(value);
    let maximum = home_backup_restore_pins(4_294_967_295);
    let overflow = home_backup_restore_pins(4_294_967_296);
    let negative = home_backup_restore_pins(-1);
    assert((pins is Some ==> pins->Some_0 as int == value as int) && maximum == Some(u32::MAX) && overflow is None && negative is None); // checks home_backup_restore_pins_rule with check_home_backup_restore_pins in home_backup_codec::restore_pins_preserve_exact_unsigned_width
}

fn check_home_backup_error_message() {
    proof {
        reveal_strlit("invalid home backup: ");
        reveal_strlit("no home");
        reveal_strlit("invalid home backup: no home");
    }
    let invalid = home_backup_error_message(&HomeBackupError::Invalid("no home"));
    let conflict = home_backup_error_message(&HomeBackupError::Conflict);
    assert(invalid@ == "invalid home backup: no home"@ && conflict@ == "home backup authority changed"@); // checks home_backup_error_message_rule with check_home_backup_error_message in home_backup_codec::validation_error_keeps_the_domain_message
}

}

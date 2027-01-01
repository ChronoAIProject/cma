use cma_core_store::home_backups::codec_rules::*;
use cma_sandbox_domain::home_backup::{
    HomeBackupError, HomeBackupFailure, HomeBackupRetentionClass, HomeBackupScheduleState,
    HomeBackupState,
};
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

fn check_home_backup_signed_counter(value: u64) {
    let refusal = || -> (error: u8) ensures error == 9 { 9 };
    assert(refusal.ensures((), 9u8));
    let kept = home_backup_signed_counter(value, refusal);
    let largest = home_backup_signed_counter(9_223_372_036_854_775_807,
        || -> u8 requires false, { 9 });
    let refused = home_backup_signed_counter(9_223_372_036_854_775_808, refusal);
    assert((kept is Ok ==> kept->Ok_0 as int == value as int) && largest == Ok::<i64, u8>(i64::MAX) && refused == Err::<i64, u8>(9)); // checks home_backup_signed_counter_rule with check_home_backup_signed_counter in home_backup_codec::counters_keep_their_value_or_the_original_refusal
}

fn check_home_backup_stored_counter(stored: i64) {
    let refusal = || -> (error: u8) ensures error == 9 { 9 };
    assert(refusal.ensures((), 9u8));
    let read = home_backup_stored_counter(stored, refusal);
    let zero = home_backup_stored_counter(0, || -> u8 requires false, { 9 });
    let refused = home_backup_stored_counter(-1, refusal);
    assert((read is Ok ==> read->Ok_0 as int == stored as int) && zero == Ok::<u64, u8>(0) && refused == Err::<u64, u8>(9)); // checks home_backup_stored_counter_rule with check_home_backup_stored_counter in home_backup_codec::counters_keep_their_value_or_the_original_refusal
}

fn check_home_backup_store_failure() {
    let transient = home_backup_store_failure(true);
    let other = home_backup_store_failure(false);
    assert(transient is Conflict && other is Unavailable); // checks home_backup_store_failure_rule with check_home_backup_store_failure in home_backup_codec::only_a_transient_reply_is_a_conflict
}

fn check_schedule_state_name(value: HomeBackupScheduleState) {
    let first = schedule_state_name(HomeBackupScheduleState::Active);
    let second = schedule_state_name(HomeBackupScheduleState::Retiring);
    let any = schedule_state_name(value);
    assert(first@ == "active"@ && second@ == "retiring"@ && (value is Erasing ==> any@ == "erasing"@)); // checks schedule_state_name_rule with check_schedule_state_name in home_backup_codec::stored_names_are_written_as_before
}

fn check_stored_schedule_state(name: &str) {
    proof {
        reveal_strlit("active");
        reveal_strlit("retiring");
        reveal_strlit("erasing");
        reveal_strlit("restoring");
        reveal_strlit("closed");
        assert(schedule_state_text(HomeBackupScheduleState::Active).len() == 6);
        assert(schedule_state_text(HomeBackupScheduleState::Active)[0] == 'a');
        assert(schedule_state_text(HomeBackupScheduleState::Retiring).len() == 8);
        assert(schedule_state_text(HomeBackupScheduleState::Retiring)[0] == 'r');
        assert(schedule_state_text(HomeBackupScheduleState::Erasing).len() == 7);
        assert(schedule_state_text(HomeBackupScheduleState::Erasing)[0] == 'e');
        assert(schedule_state_text(HomeBackupScheduleState::Restoring).len() == 9);
        assert(schedule_state_text(HomeBackupScheduleState::Restoring)[0] == 'r');
        assert(schedule_state_text(HomeBackupScheduleState::Closed).len() == 6);
        assert(schedule_state_text(HomeBackupScheduleState::Closed)[0] == 'c');
    }
    let known = stored_schedule_state("active");
    let any = stored_schedule_state(name);
    assert(known == Some(HomeBackupScheduleState::Active) && (any is Some ==> name@ == schedule_state_text(any->Some_0)) && (any is None ==> name@ != "retiring"@)); // checks stored_schedule_state_rule with check_stored_schedule_state in home_backup_codec::stored_names_keep_both_forms_of_the_derived_reader
}

fn check_backup_state_name(value: HomeBackupState) {
    let first = backup_state_name(HomeBackupState::Requested);
    let second = backup_state_name(HomeBackupState::Creating);
    let any = backup_state_name(value);
    assert(first@ == "requested"@ && second@ == "creating"@ && (value is Ready ==> any@ == "ready"@)); // checks backup_state_name_rule with check_backup_state_name in home_backup_codec::stored_names_are_written_as_before
}

fn check_stored_backup_state(name: &str) {
    proof {
        reveal_strlit("requested");
        reveal_strlit("creating");
        reveal_strlit("ready");
        reveal_strlit("failed");
        reveal_strlit("expiring");
        reveal_strlit("deleted");
        assert(backup_state_text(HomeBackupState::Requested).len() == 9);
        assert(backup_state_text(HomeBackupState::Requested)[0] == 'r');
        assert(backup_state_text(HomeBackupState::Creating).len() == 8);
        assert(backup_state_text(HomeBackupState::Creating)[0] == 'c');
        assert(backup_state_text(HomeBackupState::Ready).len() == 5);
        assert(backup_state_text(HomeBackupState::Ready)[0] == 'r');
        assert(backup_state_text(HomeBackupState::Failed).len() == 6);
        assert(backup_state_text(HomeBackupState::Failed)[0] == 'f');
        assert(backup_state_text(HomeBackupState::Expiring).len() == 8);
        assert(backup_state_text(HomeBackupState::Expiring)[0] == 'e');
        assert(backup_state_text(HomeBackupState::Deleted).len() == 7);
        assert(backup_state_text(HomeBackupState::Deleted)[0] == 'd');
    }
    let known = stored_backup_state("requested");
    let any = stored_backup_state(name);
    assert(known == Some(HomeBackupState::Requested) && (any is Some ==> name@ == backup_state_text(any->Some_0)) && (any is None ==> name@ != "creating"@)); // checks stored_backup_state_rule with check_stored_backup_state in home_backup_codec::stored_names_keep_both_forms_of_the_derived_reader
}

fn check_backup_failure_name(value: HomeBackupFailure) {
    let first = backup_failure_name(HomeBackupFailure::SourceChanged);
    let second = backup_failure_name(HomeBackupFailure::CopyTimedOut);
    let any = backup_failure_name(value);
    assert(first@ == "source_changed"@ && second@ == "copy_timed_out"@ && (value is SourceUnavailable ==> any@ == "source_unavailable"@)); // checks backup_failure_name_rule with check_backup_failure_name in home_backup_codec::stored_names_are_written_as_before
}

fn check_stored_backup_failure(name: &str) {
    proof {
        reveal_strlit("source_changed");
        reveal_strlit("copy_timed_out");
        reveal_strlit("source_unavailable");
        reveal_strlit("copy_unavailable");
        reveal_strlit("copy_missing");
        reveal_strlit("capture_cancelled");
        assert(backup_failure_text(HomeBackupFailure::SourceChanged).len() == 14);
        assert(backup_failure_text(HomeBackupFailure::SourceChanged)[0] == 's');
        assert(backup_failure_text(HomeBackupFailure::CopyTimedOut).len() == 14);
        assert(backup_failure_text(HomeBackupFailure::CopyTimedOut)[0] == 'c');
        assert(backup_failure_text(HomeBackupFailure::SourceUnavailable).len() == 18);
        assert(backup_failure_text(HomeBackupFailure::SourceUnavailable)[0] == 's');
        assert(backup_failure_text(HomeBackupFailure::CopyUnavailable).len() == 16);
        assert(backup_failure_text(HomeBackupFailure::CopyUnavailable)[0] == 'c');
        assert(backup_failure_text(HomeBackupFailure::CopyMissing).len() == 12);
        assert(backup_failure_text(HomeBackupFailure::CopyMissing)[0] == 'c');
        assert(backup_failure_text(HomeBackupFailure::CaptureCancelled).len() == 17);
        assert(backup_failure_text(HomeBackupFailure::CaptureCancelled)[0] == 'c');
    }
    let known = stored_backup_failure("source_changed");
    let any = stored_backup_failure(name);
    assert(known == Some(HomeBackupFailure::SourceChanged) && (any is Some ==> name@ == backup_failure_text(any->Some_0)) && (any is None ==> name@ != "copy_timed_out"@)); // checks stored_backup_failure_rule with check_stored_backup_failure in home_backup_codec::stored_names_keep_both_forms_of_the_derived_reader
}

fn check_retention_class_name(value: HomeBackupRetentionClass) {
    let first = retention_class_name(HomeBackupRetentionClass::Short);
    let second = retention_class_name(HomeBackupRetentionClass::Hourly);
    let any = retention_class_name(value);
    assert(first@ == "short"@ && second@ == "hourly"@ && (value is Daily ==> any@ == "daily"@)); // checks retention_class_name_rule with check_retention_class_name in home_backup_codec::stored_names_are_written_as_before
}

fn check_stored_retention_class(name: &str) {
    proof {
        reveal_strlit("short");
        reveal_strlit("hourly");
        reveal_strlit("daily");
        assert(retention_class_text(HomeBackupRetentionClass::Short).len() == 5);
        assert(retention_class_text(HomeBackupRetentionClass::Short)[0] == 's');
        assert(retention_class_text(HomeBackupRetentionClass::Hourly).len() == 6);
        assert(retention_class_text(HomeBackupRetentionClass::Hourly)[0] == 'h');
        assert(retention_class_text(HomeBackupRetentionClass::Daily).len() == 5);
        assert(retention_class_text(HomeBackupRetentionClass::Daily)[0] == 'd');
    }
    let known = stored_retention_class("short");
    let any = stored_retention_class(name);
    assert(known == Some(HomeBackupRetentionClass::Short) && (any is Some ==> name@ == retention_class_text(any->Some_0)) && (any is None ==> name@ != "hourly"@)); // checks stored_retention_class_rule with check_stored_retention_class in home_backup_codec::stored_names_keep_both_forms_of_the_derived_reader
}

proof fn home_backup_signed_counter_has_unique_result<E, Refusal: FnOnce() -> E>(
    value: u64,
    refusal: Refusal,
    one: Result<i64, E>,
    other: Result<i64, E>,
)
    requires
        home_backup_signed_counter_one_answer(value, refusal),
        home_backup_signed_counter_rule(value, refusal, one),
        home_backup_signed_counter_rule(value, refusal, other),
    ensures
        one == other,
{
}

proof fn home_backup_stored_counter_has_unique_result<E, Refusal: FnOnce() -> E>(
    stored: i64,
    refusal: Refusal,
    one: Result<u64, E>,
    other: Result<u64, E>,
)
    requires
        home_backup_stored_counter_one_answer(stored, refusal),
        home_backup_stored_counter_rule(stored, refusal, one),
        home_backup_stored_counter_rule(stored, refusal, other),
    ensures
        one == other,
{
}

}

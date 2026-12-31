use cma_sandbox_domain::home_backup::{
    backup_decimal_encoding, backup_decimal_suffix, backup_holder_split, backup_identity_matches, backup_identity_rule, backup_timestamp_value, deletion_timestamp,
    check_backup_authority, check_backup_lease, counter, nonempty, validate_backup_custody_keys,
    timestamp, HomeBackup, validate_lease_fields, HomeBackupError, HomeBackupLease,
    HomeBackupSchedule, HomeBackupScheduleState,
};
use cma_types::clock::utc_text_result;
use vstd::prelude::*;

verus! {

proof fn backup_timestamp_decodes(text: Seq<char>, decoded: Option<u64>)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text), decoded),
    ensures backup_timestamp_value(text) == match decoded {
        Some(time) => Ok(time),
        None => Err(HomeBackupError::Invalid("noncanonical timestamp")),
    },
{
    assert(deletion_timestamp(text) == decoded);
}

pub fn check_backup_timestamp(valid: &str, malformed: &str)
    requires utc_text_result(valid, Some(10)), utc_text_result(malformed, None),
{
    proof {
        backup_timestamp_decodes(valid@, Some(10));
        backup_timestamp_decodes(malformed@, None);
    }
    let parsed = timestamp(valid);
    let refused = timestamp(malformed);
    assert(parsed == Ok(10) && refused == Err(HomeBackupError::Invalid("noncanonical timestamp"))); // checks backup_timestamp_rule with check_backup_timestamp in home_backup_cases::home_backup_scalar_validation_matches_existing_refusals
}

pub fn check_backup_identifier(value: &str) {
    proof {
        reveal_strlit("name");
        reveal_strlit("name ");
        reveal_strlit("invalid identifier");
    }
    let normal = nonempty("name");
    let padded = nonempty("name ");
    assert(normal == Ok(()) && padded == Err(HomeBackupError::Invalid("invalid identifier"))); // checks backup_identifier_rule with check_backup_identifier in home_backup_cases::home_backup_scalar_validation_matches_existing_refusals
    let accepted = nonempty(value);
    assert(accepted == Ok(()) ==> value@.len() > 0
        && !value@[0].is_whitespace() && !value@.last().is_whitespace());
}

pub fn check_backup_counter(value: u64) {
    let empty = counter(0);
    let lowest = counter(1);
    let high = counter(i64::MAX as u64 + 1);
    assert(empty == Err(HomeBackupError::Invalid("invalid counter")) && lowest == Ok(()) // checks backup_counter_rule with check_backup_counter in home_backup_cases::home_backup_scalar_validation_matches_existing_refusals
        && high == Err(HomeBackupError::Invalid("invalid counter")));
    let observed = counter(value);
    assert(observed == Ok(()) <==> 0 < value <= i64::MAX as u64);
}

pub fn check_backup_lease_fields(valid: &str, malformed: &str)
    requires utc_text_result(valid, Some(10)), utc_text_result(malformed, None),
{
    proof {
        backup_timestamp_decodes(valid@, Some(10));
        backup_timestamp_decodes(malformed@, None);
    }
    let lease = validate_lease_fields(1, valid);
    let bad_fence = validate_lease_fields(0, malformed);
    assert(lease == Ok(()) && bad_fence == Err(HomeBackupError::Invalid("invalid counter"))); // checks backup_lease_fields_rule with check_backup_lease_fields in home_backup_cases::home_backup_scalar_validation_matches_existing_refusals
}

pub fn check_backup_lease_order(lease: &HomeBackupLease)
    requires lease.holder@ == "a:b"@,
{
    proof {
        reveal_strlit("a:b");
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a:b"@ =~= seq!['a', ':', 'b']);
        assert("a"@ =~= seq!['a']);
        assert("b"@ =~= seq!['b']);
        assert(lease.holder@ =~= "a"@ + seq![':'] + "b"@);
        assert(backup_holder_split(lease.holder@, Some(("a", "b"))));
    }
    let fail = |_value: &str| -> (r: bool) ensures !r { false };
    let ok = |_value: &str| -> (r: bool) ensures r { true };
    let malformed_attempt = check_backup_lease(lease, Some(("a", "b")), fail, ok);
    let malformed_token = check_backup_lease(lease, Some(("a", "b")), ok, fail);
    assert(malformed_attempt == Err(HomeBackupError::Invalid("invalid holder attempt")) // checks backup_lease_rule with check_backup_lease_order in home_backup_cases::lease_validation_preserves_holder_token_and_fence_priority
        && malformed_token == Err(HomeBackupError::Invalid("invalid lease token"))) by {
        assert forall|value: &str, r: bool| #[trigger] fail.ensures((value,), r) implies !r by {};
        assert forall|value: &str, r: bool| #[trigger] ok.ensures((value,), r) implies r by {};
    };
}

pub fn check_backup_authority_order(lease: &Option<HomeBackupLease>)
    requires lease is Some, lease->Some_0.fence == 5,
{
    let valid = |_lease: &HomeBackupLease| -> (r: Result<(), HomeBackupError>)
        ensures r == Ok(()),
    { Ok(()) };
    let invalid = |_lease: &HomeBackupLease| -> (r: Result<(), HomeBackupError>)
        ensures r == Err(HomeBackupError::Exhausted),
    { Err(HomeBackupError::Exhausted) };
    let exact = check_backup_authority(lease, 6, valid);
    let high = check_backup_authority(lease, 5, valid);
    let malformed = check_backup_authority(lease, 5, invalid);
    assert(exact == Ok(()) && high == Err(HomeBackupError::Invalid("lease exceeds fence high water")) // checks backup_authority_rule with check_backup_authority_order in home_backup_cases::lease_validation_preserves_holder_token_and_fence_priority
        && malformed == Err(HomeBackupError::Exhausted)) by {
        assert forall|lease: &HomeBackupLease, r: Result<(), HomeBackupError>|
            #[trigger] valid.ensures((lease,), r) implies r == Ok(()) by {};
        assert forall|lease: &HomeBackupLease, r: Result<(), HomeBackupError>|
            #[trigger] invalid.ensures((lease,), r) implies r == Err(HomeBackupError::Exhausted) by {};
    };
}


pub fn check_schedule_prefix_missing_pair(
    original: &HomeBackupSchedule,
)
    requires
        original.id@ == "a"@, original.home.mode@ == "a"@,
        original.home.home_source_id@ == "a"@, original.home.home_identity@ == "a"@,
        original.home.source_reference is None, original.revision == 1, original.next_fence == 2,
        original.last_ready_at is None, original.last_ready_backup_id is Some,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(original.next_due_at@), Some(10)),
{
    proof {
        reveal_strlit("a");
        backup_timestamp_decodes(original.next_due_at@, Some(10));
    }
    let refused = original.validate_schedule_prefix();
    assert(refused == Err(HomeBackupError::Invalid("incomplete latest ready point"))); // checks backup_schedule_prefix_rule with check_schedule_prefix_missing_pair in home_backup_cases::schedule_validation_keeps_exact_authority_and_error_order
}

pub fn check_schedule_suffix_closed(schedule: &HomeBackupSchedule)
    requires schedule.state is Closed, schedule.in_flight is None, schedule.lease is Some,
{
    let refused = schedule.validate_schedule_suffix();
    assert(refused == Err(HomeBackupError::Invalid("closed schedule retains capture authority"))); // checks backup_schedule_suffix_rule with check_schedule_suffix_closed in home_backup_cases::schedule_validation_keeps_exact_authority_and_error_order
}

pub fn check_schedule_validation_precedes_closed_gate(schedule: &HomeBackupSchedule)
    requires
        schedule.id@ == "a"@, schedule.home.mode@ == "a"@,
        schedule.home.home_source_id@ == "a"@, schedule.home.home_identity@ == "a"@,
        schedule.home.source_reference is None, schedule.revision == 1, schedule.next_fence == 2,
        schedule.last_ready_at is None, schedule.last_ready_backup_id is None,
        schedule.state is Closed, schedule.in_flight is None, schedule.lease is Some,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(schedule.next_due_at@), Some(10)),
{
    proof {
        reveal_strlit("a");
        backup_timestamp_decodes(schedule.next_due_at@, Some(10));
    }
    let refusal = |_lease: &HomeBackupLease| -> (r: Result<(), HomeBackupError>)
        ensures r == Err(HomeBackupError::Exhausted),
    { Err(HomeBackupError::Exhausted) };
    let failed = schedule.validate_checked_schedule(refusal);
    assert(failed == Err(HomeBackupError::Exhausted)) by { // checks backup_schedule_validation_rule with check_schedule_validation_precedes_closed_gate in home_backup_cases::schedule_validation_keeps_exact_authority_and_error_order
        assert forall|lease: &HomeBackupLease, r: Result<(), HomeBackupError>|
            #[trigger] refusal.ensures((lease,), r) implies r == Err(HomeBackupError::Exhausted) by {};
    };
}


pub fn check_record_state_evidence(backup: &HomeBackup)
    requires backup.state is Failed, backup.failure is None,
{
    let refused = backup.validate_state_evidence();
    assert(refused == Err(HomeBackupError::Invalid("failure state and reason disagree"))); // checks backup_record_state_rule with check_record_state_evidence in home_backup_cases::backup_state_validation_keeps_first_evidence_refusal
}


pub fn check_capture_history_allows_equal_start(backup: &HomeBackup)
    requires
        backup.cut.source_creation_time is Some, backup.cut.ready_at is None,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(backup.cut.requested_at@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(backup.cut.source_creation_time->Some_0@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(backup.retention.expires_at@), Some(30)),
{
    proof {
        backup_timestamp_decodes(backup.cut.requested_at@, Some(10));
        backup_timestamp_decodes(backup.cut.source_creation_time->Some_0@, Some(10));
        backup_timestamp_decodes(backup.retention.expires_at@, Some(30));
    }
    let checked = backup.validate_capture_history();
    assert(checked == Ok(())); // checks backup_capture_history_rule with check_capture_history_allows_equal_start in home_backup_cases::backup_capture_history_checks_exact_start_and_ready_bounds
}


pub fn check_backup_decimal_epoch(matching: &[u8], padded: &[u8], different: &[u8])
    requires
        matching@ == seq![b'x', b'1', b'7'],
        padded@ == seq![b'x', b'0', b'1', b'7'],
        different@ == seq![b'x', b'1', b'8'],
{
    proof {
        reveal_with_fuel(backup_decimal_encoding, 2);
        assert(backup_decimal_encoding(17) =~= seq![b'1', b'7']);
        assert(matching@.subrange(1, 3) =~= seq![b'1', b'7']);
        assert(padded@.subrange(1, 4) =~= seq![b'0', b'1', b'7']);
        assert(different@.subrange(1, 3) =~= seq![b'1', b'8']);
    }
    let accepted = backup_decimal_suffix(matching, 1, 17);
    let extra = backup_decimal_suffix(padded, 1, 17);
    let foreign = backup_decimal_suffix(different, 1, 17);
    assert(accepted && !extra && !foreign); // checks backup_decimal_suffix_rule with check_backup_decimal_epoch in home_backup_cases::backup_identity_uses_exact_sandbox_and_canonical_epoch
}

pub fn check_backup_identity(accepted: &[u8], foreign: &[u8], bad_prefix: &[u8], sandbox: &[u8])
    requires
        sandbox@ == seq![b'a'],
        accepted@ == seq![b'h', b'b', b'-', b'a', b'-', b'7'],
        foreign@ == seq![b'h', b'b', b'-', b'c', b'-', b'7'],
        bad_prefix@ == seq![b'h', b'b', b'_', b'a', b'-', b'7'],
{
    proof {
        assert(backup_decimal_encoding(7) =~= seq![b'7']);
        assert(accepted@.subrange(5, 6) =~= seq![b'7']);
        assert(bad_prefix@.subrange(5, 6) =~= seq![b'7']);
        assert forall|i: int| 0 <= i < sandbox@.len() implies #[trigger] accepted@[i + 3] == sandbox@[i] by {
            assert(i == 0);
        };
        assert(foreign@[3] != sandbox@[0]);
    }
    let correct = backup_identity_matches(accepted, sandbox, 7);
    let wrong_sandbox = backup_identity_matches(foreign, sandbox, 7);
    let wrong_prefix = backup_identity_matches(bad_prefix, sandbox, 7);
    assert(correct && !wrong_sandbox && !wrong_prefix) by { // checks backup_identity_rule with check_backup_identity in home_backup_cases::backup_identity_uses_exact_sandbox_and_canonical_epoch
        assert(accepted@.len() == 6 && sandbox@.len() == 1 && accepted@[4] == b'-');
        assert(backup_identity_rule(accepted@, sandbox@, 7, true));
        assert(foreign@.len() == 6 && sandbox@.len() == 1);
        assert(foreign@[3] != sandbox@[0]);
        assert(backup_identity_rule(foreign@, sandbox@, 7, false)) by {
            if backup_identity_rule(foreign@, sandbox@, 7, true) {
                assert(foreign@[0int + 3] == sandbox@[0]);
            }
        };
    };
}

pub fn check_backup_custody_keys(keys: &[String])
    requires keys@.len() == 2, keys@[0]@ == "a"@, keys@[1]@ == "a"@,
{
    proof { reveal_strlit("a"); }
    let repeated = validate_backup_custody_keys(keys);
    let absent = validate_backup_custody_keys(&[]);
    assert(repeated == Err(HomeBackupError::Invalid("duplicate custody key identity")) // checks backup_custody_keys_rule with check_backup_custody_keys in home_backup_cases::custody_keys_validate_all_original_text_before_duplicates
        && absent == Ok(()));
}


pub fn check_backup_record_header(backup: &HomeBackup)
    requires backup.sandbox_id@.len() == 0,
{
    let invalid = backup.validate_backup_header();
    assert(invalid == Err(HomeBackupError::Invalid("invalid identifier"))); // checks backup_record_header_rule with check_backup_record_header in home_backup_cases::backup_record_refuses_identity_before_custody_and_erasure
}

pub fn check_backup_record_validation(backup: &HomeBackup)
    requires backup.sandbox_id@.len() == 0,
{
    let validate = |_lease: &HomeBackupLease| -> (r: Result<(), HomeBackupError>)
        ensures r == Ok(()),
    { Ok(()) };
    let invalid = backup.validate_checked_backup(validate);
    assert(invalid == Err(HomeBackupError::Invalid("invalid identifier"))); // checks backup_record_validation_rule with check_backup_record_validation in home_backup_cases::backup_record_refuses_identity_before_custody_and_erasure
}

}

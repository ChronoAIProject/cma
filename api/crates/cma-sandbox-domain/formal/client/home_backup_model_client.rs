use cma_sandbox_domain::home_backup::{
    backup_holder_split, check_backup_authority, check_backup_lease, counter, increment, nonempty,
    stored_timestamp, timestamp, HomeBackup, validate_lease_fields, HomeBackupError, HomeBackupLease, HomeBackupRetirementPlan,
    HomeBackupSchedule, HomeBackupScheduleState,
};
use cma_types::clock::utc_text_result;
use vstd::prelude::*;

verus! {

pub fn check_backup_increment(value: u64) {
    let next = increment(value);
    assert(next is Ok <==> value < 9_223_372_036_854_775_807);
    assert(next is Ok ==> next->Ok_0 as int == value as int + 1);
    let last = increment(9_223_372_036_854_775_806);
    let exhausted = increment(9_223_372_036_854_775_807);
    assert(last == Ok(9_223_372_036_854_775_807u64) && exhausted == Err(HomeBackupError::Exhausted)); // checks backup_increment_rule with check_backup_increment in backup_counter_successor_refuses_past_the_signed_store_bound
}

/// Tie a stored text to the clock through the public parser.
fn clock_reads(text: &str, seconds: Ghost<Option<u64>>)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text@), seconds@),
    ensures cma_sandbox_domain::home_backup::backup_timestamp_value(text@) == match seconds@ {
        Some(time) => Ok(time),
        None => Err(HomeBackupError::Invalid("noncanonical timestamp")),
    },
{
    let _read = timestamp(text);
}

pub fn check_backup_timestamp(valid: &str, malformed: &str)
    requires utc_text_result(valid, Some(10)), utc_text_result(malformed, None),
{
    let parsed = timestamp(valid);
    let refused = timestamp(malformed);
    assert(parsed == Ok(10) && refused == Err(HomeBackupError::Invalid("noncanonical timestamp"))); // checks backup_timestamp_rule with check_backup_timestamp in home_backup_cases::home_backup_scalar_validation_matches_existing_refusals
}

pub fn check_stored_timestamp(text: &str) {
    let public = timestamp(text);
    let stored = stored_timestamp(text);
    assert(stored == public); // checks stored_timestamp_rule with check_stored_timestamp in home_backup_cases::a_stored_time_is_read_like_a_public_one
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
    clock_reads(valid, Ghost(Some(10)));
    clock_reads(malformed, Ghost(None));
    let lease = validate_lease_fields(1, valid);
    let bad_fence = validate_lease_fields(0, malformed);
    assert(lease == Ok(()) && bad_fence == Err(HomeBackupError::Invalid("invalid counter"))); // checks backup_lease_fields_rule with check_backup_lease_fields in home_backup_cases::home_backup_scalar_validation_matches_existing_refusals
}

pub fn check_backup_retirement(active: HomeBackupSchedule, retiring: HomeBackupSchedule)
    requires active.state is Active, active.next_fence == 8, active.revision == 4,
        retiring.state is Retiring,
{
    let ghost prior = active;
    let ghost old = retiring;
    let fresh = active.plan_retirement();
    let replay = retiring.plan_retirement();
    assert(fresh is Ok && fresh->Ok_0 is Advance && replay == Ok(HomeBackupRetirementPlan::Existing(old)));
    let Ok(HomeBackupRetirementPlan::Advance(next)) = fresh else {
        assert(false);
        return;
    };
    assert(next.next_fence == 9 && next.revision == 5 && next.lease == prior.lease); // checks backup_retirement_rule with check_backup_retirement in home_backup_cases::home_backup_retirement_uses_the_original_drain_deadline
    assert(next.in_flight == prior.in_flight && next.id == prior.id && next.home == prior.home);
}


pub fn check_backup_lease_order(lease: &HomeBackupLease)
    requires
        lease.holder@ == "deployment:attempt"@, lease.fence == 5,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(lease.expires_at@), Some(31)),
{
    clock_reads(lease.expires_at.as_str(), Ghost(Some(31)));
    proof {
        reveal_strlit("deployment:attempt");
        reveal_strlit("deployment");
        reveal_strlit("attempt");
        assert(lease.holder@ =~= "deployment"@ + seq![':'] + "attempt"@);
        assert forall|i: int| 0 <= i < "attempt"@.len() implies #[trigger] "attempt"@[i] != ':' by {};
        assert(backup_holder_split(lease.holder@, Some(("deployment", "attempt"))));
    }
    let malformed_attempt = check_backup_lease(lease, Some(("deployment", "attempt")), false, false);
    let malformed_token = check_backup_lease(lease, Some(("deployment", "attempt")), true, false);
    let accepted = check_backup_lease(lease, Some(("deployment", "attempt")), true, true);
    assert(malformed_attempt == Err(HomeBackupError::Invalid("invalid holder attempt")) // checks backup_lease_rule with check_backup_lease_order in home_backup_cases::lease_validation_preserves_holder_token_and_fence_priority
        && malformed_token == Err(HomeBackupError::Invalid("invalid lease token"))
        && accepted == Ok(()));
}

pub fn check_backup_authority_order(lease: &Option<HomeBackupLease>)
    requires lease is Some, lease->Some_0.fence == 5,
{
    let exact = check_backup_authority(lease, 6, Some(Ok(())));
    let high = check_backup_authority(lease, 5, Some(Ok(())));
    let malformed = check_backup_authority(lease, 5, Some(Err(HomeBackupError::Exhausted)));
    let unchecked = check_backup_authority(lease, 6, None);
    let stray = check_backup_authority(&None, 6, Some(Ok(())));
    let empty = check_backup_authority(&None, 6, None);
    assert(exact == Ok(()) && high == Err(HomeBackupError::Invalid("lease exceeds fence high water")) // checks backup_authority_rule with check_backup_authority_order in home_backup_cases::lease_validation_preserves_holder_token_and_fence_priority
        && malformed == Err(HomeBackupError::Exhausted) && empty == Ok(()));
    assert(unchecked == Err(HomeBackupError::Invalid("lease check does not match the stored lease"))
        && stray == unchecked);
}


pub fn check_backup_schedule_claim(
    schedule: &HomeBackupSchedule, at: &str, lease: HomeBackupLease, malformed: HomeBackupLease,
)
    requires
        schedule.state is Active, schedule.lease is None, schedule.next_fence == 5,
        schedule.revision == 9, lease.fence == 5, utc_text_result(at, Some(30)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(schedule.next_due_at@), Some(30)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(lease.expires_at@), Some(31)),
{
    clock_reads(at, Ghost(Some(30)));
    clock_reads(schedule.next_due_at.as_str(), Ghost(Some(30)));
    clock_reads(lease.expires_at.as_str(), Ghost(Some(31)));
    let ghost offered = lease;
    let plan = schedule.plan_claim(at, lease, Ok(()));
    let refused = schedule.plan_claim(at, malformed, Err(HomeBackupError::Exhausted));
    assert(plan is Ok && plan->Ok_0.next_fence == 6 && plan->Ok_0.revision == 10 // checks backup_schedule_claim_rule with check_backup_schedule_claim in home_backup_cases::home_backup_claim_keeps_both_successors_and_the_actual_lease
        && plan->Ok_0.lease == offered && refused == Err(HomeBackupError::Exhausted));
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
    clock_reads(original.next_due_at.as_str(), Ghost(Some(10)));
    proof {
        reveal_strlit("a");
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
        schedule.in_flight is None, schedule.lease is Some, schedule.lease->Some_0.fence == 1,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(schedule.next_due_at@), Some(10)),
{
    clock_reads(schedule.next_due_at.as_str(), Ghost(Some(10)));
    proof {
        reveal_strlit("a");
    }
    let failed = schedule.validate_checked_schedule(Some(Err(HomeBackupError::Exhausted)));
    let unchecked = schedule.validate_checked_schedule(None);
    let checked = schedule.validate_checked_schedule(Some(Ok(())));
    assert(failed == Err(HomeBackupError::Exhausted) // checks backup_schedule_validation_rule with check_schedule_validation_precedes_closed_gate in home_backup_cases::schedule_validation_keeps_exact_authority_and_error_order
        && unchecked == Err(HomeBackupError::Invalid("lease check does not match the stored lease")));
    assert(checked == if schedule.state is Closed {
        Err(HomeBackupError::Invalid("closed schedule retains capture authority"))
    } else {
        Ok(())
    });
}


pub fn check_record_fields_identity_first(backup: &HomeBackup, identity: &str, distinct: usize) {
    let checked = backup.validate_fields(identity, distinct);
    assert(checked == Ok(()) ==> backup.id@ == identity@ && distinct == backup.custody.auth_key_ids@.len()); // checks backup_record_fields_rule with check_record_fields_identity_first in home_backup_cases::backup_record_fields_keep_their_refusal_order
    assert(checked == Ok(()) ==> backup.storage.restore_size_bytes != Some(0u64) && backup.revision > 0 && backup.next_fence > 0);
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
    clock_reads(backup.cut.requested_at.as_str(), Ghost(Some(10)));
    if let Some(present) = &backup.cut.source_creation_time {
        clock_reads(present.as_str(), Ghost(Some(10)));
    }
    clock_reads(backup.retention.expires_at.as_str(), Ghost(Some(30)));
    let checked = backup.validate_capture_history();
    assert(checked == Ok(())); // checks backup_capture_history_rule with check_capture_history_allows_equal_start in home_backup_cases::backup_capture_history_checks_exact_start_and_ready_bounds
}

}

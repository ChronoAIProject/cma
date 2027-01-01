use cma_operation_runner::agent_ownership::{
    maintenance_rules::{
        containment, error_reason, heartbeat_record, heartbeat_refusal, legacy_heartbeat_outcome,
        member_is_serving, observation_is_enough, owner_renewal_end, refused_extension_is_settled,
        rejected_heartbeat, renewal_is_obsolete, retired_owner_is_skipped, retry_expiry_is_asked,
        revoked_renewal_goes_on, stop_is_planned, unconfirmed_write_is_read_back, withdrawn_view,
        Containment, HeartbeatOutcome, OwnerRenewalEnd, ReceiverCancellation,
    },
    HeartbeatError,
};
use cma_sandbox_domain::ownership::OwnershipError;

verus! {

pub fn check_heartbeat_record() {
    let stale: HeartbeatOutcome<u64> = rejected_heartbeat(&OwnershipError::Stale);
    let foreign: HeartbeatOutcome<u64> = rejected_heartbeat(&OwnershipError::IncompatibleProtocol);
    assert(stale is Stale && foreign is Invalid); // checks rejected_heartbeat_result with check_heartbeat_record in maintenance_rules::a_refused_heartbeat_keeps_its_name
    let late: HeartbeatOutcome<u64> = heartbeat_refusal(&HeartbeatError::Deadline);
    let refused: HeartbeatOutcome<u64> = heartbeat_refusal(&HeartbeatError::Store(OwnershipError::Stale));
    assert(late is Timeout && refused is Stale); // checks heartbeat_refusal_result with check_heartbeat_record in maintenance_rules::a_store_deadline_is_a_timeout
    let accepted = legacy_heartbeat_outcome(Ok(Some(9u64)), None, 0);
    let skipped = legacy_heartbeat_outcome(Ok(None::<u64>), Some(HeartbeatOutcome::Timeout), 1);
    let dropped = legacy_heartbeat_outcome(Ok(None::<u64>), None, 1);
    let ended = legacy_heartbeat_outcome(Err::<Option<u64>, _>(&OwnershipError::Stale), Some(HeartbeatOutcome::Timeout), 1);
    assert(accepted == HeartbeatOutcome::Confirmed(9u64) && skipped is Timeout && dropped is Cancelled && ended is Stale); // checks legacy_heartbeat_outcome_result with check_heartbeat_record in maintenance_rules::an_unavailable_heartbeat_is_stale_once_the_lease_has_ended
    let confirmed = heartbeat_record(HeartbeatOutcome::Confirmed(9u64));
    let cancelled = heartbeat_record(HeartbeatOutcome::<u64>::Cancelled);
    assert(confirmed.0@ == "confirmed"@ && confirmed.1 == Some(9u64) && cancelled.0@ == "cancelled"@ && cancelled.1 is None); // checks heartbeat_record_result with check_heartbeat_record in maintenance_rules::only_a_confirmed_heartbeat_records_a_deadline
}

pub fn check_member_state() {
    let withdrawn = withdrawn_view(Some((3, 5)));
    let gone = withdrawn_view(None);
    assert(withdrawn == Some((4u64, 6u64)) && gone is None); // checks withdrawn_view_result with check_member_state in maintenance_rules::only_a_confirmed_view_is_withdrawn
    let serves = member_is_serving(1, false, false);
    let ended = member_is_serving(0, false, false);
    let draining = member_is_serving(1, true, false);
    let failed = member_is_serving(1, false, true);
    assert(serves && !ended && !draining && !failed); // checks serving_member_result with check_member_state in maintenance_rules::a_member_serves_only_with_a_live_lease
    let planned = stop_is_planned(true, false);
    let broken = stop_is_planned(true, true);
    let running = stop_is_planned(false, false);
    assert(planned && !broken && !running); // checks planned_stop_result with check_member_state in maintenance_rules::a_failed_drain_is_no_planned_stop
}

pub fn check_owner_renewal() {
    let retired = renewal_is_obsolete(true, false);
    let cancelled = renewal_is_obsolete(false, true);
    let current = renewal_is_obsolete(false, false);
    assert(retired && cancelled && !current); // checks obsolete_renewal_result with check_owner_renewal in maintenance_rules::a_retired_or_cancelled_owner_is_obsolete
    let late = owner_renewal_end(None::<Result<u64, OwnershipError>>, true);
    let renewed = owner_renewal_end(Some(Ok(7u64)), true);
    let skipped = owner_renewal_end(Some(Err::<u64, _>(OwnershipError::Stale)), true);
    let lost = owner_renewal_end(Some(Err::<u64, _>(OwnershipError::Stale)), false);
    assert((late matches OwnerRenewalEnd::Contain(cause) && cause@ == "renewal_call_timeout"@) && renewed == OwnerRenewalEnd::Publish(7u64) && skipped is Skip && lost == OwnerRenewalEnd::<u64>::Refuse(OwnershipError::Stale)); // checks owner_renewal_end_result with check_owner_renewal in maintenance_rules::a_renewal_without_an_answer_contains_its_owner
    let settled = refused_extension_is_settled(1, true);
    let expired = refused_extension_is_settled(0, true);
    let live = refused_extension_is_settled(1, false);
    assert(settled && !expired && !live); // checks refused_extension_result with check_owner_renewal in maintenance_rules::a_refused_extension_needs_a_live_member
    let now = containment(ReceiverCancellation::CancelledWhileLive, false);
    let handed_over = containment(ReceiverCancellation::NotLive, true);
    let gone = containment(ReceiverCancellation::NotLive, false);
    assert(now is Cancelled && handed_over is Settled && gone is OwnerLost); // checks containment_result with check_owner_renewal in maintenance_rules::a_receiver_without_authority_is_an_owner_lost
}

pub fn check_batch_choice() {
    let enough = observation_is_enough(true, false, 0, true, true);
    let retrying = observation_is_enough(true, true, 0, true, true);
    let short = observation_is_enough(true, false, 1, true, true);
    let full = observation_is_enough(true, false, 0, true, false);
    assert(enough && !retrying && !short && !full); // checks observation_result with check_batch_choice in maintenance_rules::owners_are_only_observed_with_time_and_room
    let read = unconfirmed_write_is_read_back(true, true, 1);
    let late = unconfirmed_write_is_read_back(true, true, 0);
    let legacy = unconfirmed_write_is_read_back(false, true, 1);
    assert(read && !late && !legacy); // checks write_readback_result with check_batch_choice in maintenance_rules::an_unconfirmed_write_is_read_back_before_the_cutoff
    let stale = error_reason(&OwnershipError::Stale);
    let foreign = error_reason(&OwnershipError::IncompatibleProtocol);
    assert(stale@ == "stale"@ && foreign@ == "incompatible_protocol"@); // checks error_reason_result with check_batch_choice in maintenance_rules::every_error_is_reported_under_its_name
}

pub fn check_retry_expiry_request() {
    let serving = retry_expiry_is_asked(true, true);
    let ended = retry_expiry_is_asked(true, false);
    let legacy = retry_expiry_is_asked(false, true);
    assert(serving && !ended && !legacy); // checks retry_expiry_asked_result with check_retry_expiry_request in maintenance_rules::only_a_serving_containing_member_asks_for_a_retry_expiry
}

pub fn check_retired_owner() {
    let retired = retired_owner_is_skipped(true, false, true);
    let legacy = retired_owner_is_skipped(false, false, true);
    let current = retired_owner_is_skipped(true, true, true);
    let refused = retired_owner_is_skipped(true, false, false);
    assert(retired && !legacy && !current && !refused); // checks retired_owner_result with check_retired_owner in maintenance_rules::only_a_retired_retry_expiry_is_passed_over
}

pub fn check_revoked_renewal() {
    let given = revoked_renewal_goes_on(true, false);
    let retired = revoked_renewal_goes_on(false, true);
    let lost = revoked_renewal_goes_on(false, false);
    assert(given && retired && !lost); // checks revoked_renewal_result with check_revoked_renewal in maintenance_rules::a_lost_owner_ends_its_renewal
}

}

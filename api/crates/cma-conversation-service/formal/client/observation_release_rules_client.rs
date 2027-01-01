use cma_conversation_service::observation_release_rules::*;
use vstd::prelude::*;

verus! {

pub fn observation_release_selects_only_the_named_live_subscriber() {
    let inspect = observation_release_subscriber(Some(true), Some(19), None);
    let admit = observation_release_subscriber(Some(true), Some(19), Some(Some(false)));
    let terminal = observation_release_subscriber(Some(true), Some(19), Some(Some(true)));
    let missing = observation_release_subscriber(Some(true), Some(19), Some(None));
    let unknown = observation_release_subscriber(Some(true), None, Some(Some(false)));
    let expired = observation_release_subscriber(Some(false), Some(19), Some(Some(false)));
    assert((inspect matches SubscriberRelease::Inspect(id) && id == 19) && admit is Ready && terminal is Refused && missing is Refused && unknown is Refused && expired is Refused); // checks observation_release_subscriber_rule with observation_release_rules_client::observation_release_selects_only_the_named_live_subscriber in observation_release_rules::observation_release_selects_only_the_named_live_subscriber
}

pub fn observation_header_uses_only_the_exact_snapshot_incarnation() {
    let present = (8u64, 13u64);
    let allowed = observation_snapshot_incarnation(Some(("created", &present)), "created");
    let wrong = observation_snapshot_incarnation(Some(("newer", &present)), "created");
    let missing = observation_snapshot_incarnation::<(u64, u64)>(None, "created");
    assert((allowed matches Ok(payload) && *payload == (8u64, 13u64)) && (wrong matches Err(ObservationSnapshotFailure::Incarnation)) && (missing matches Err(ObservationSnapshotFailure::Missing))); // checks observation_snapshot_incarnation_rule with observation_release_rules_client::observation_header_uses_only_the_exact_snapshot_incarnation in observation_release_rules::observation_header_uses_only_the_exact_snapshot_incarnation
}

pub fn observation_release_replies_with_the_original_terminal_error() {
    let first = 23u64;
    let current = 44u64;
    let inspect = observation_release_failure::<u64>(true, None);
    let retained = observation_release_failure(true, Some(Some(&first)));
    let missing = observation_release_failure::<u64>(true, Some(None));
    let live = observation_release_failure(false, Some(Some(&current)));
    assert(inspect is InspectRetained && (retained matches ReleaseFailure::ReplyRetained(error) && *error == 23));
    assert(live is PublishCurrent && missing is PublishCurrent); // checks observation_release_failure_rule with observation_release_rules_client::observation_release_replies_with_the_original_terminal_error in observation_release_rules::observation_release_replies_with_the_original_terminal_error
}

pub fn observation_release_waits_only_for_a_partial_batch_with_multiple_readers() {
    let no_reader = observation_release_wait(0, 1, 100);
    let one_reader = observation_release_wait(1, 1, 100);
    let wait = observation_release_wait(2, 99, 100);
    let full = observation_release_wait(2, 100, 100);
    assert(!no_reader && !one_reader && wait && !full); // checks observation_release_wait_rule with observation_release_rules_client::observation_release_waits_only_for_a_partial_batch_with_multiple_readers in observation_release_rules::observation_release_waits_only_for_a_partial_batch_with_multiple_readers
}

}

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

}

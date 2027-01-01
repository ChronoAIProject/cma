use cma_conversation_service::observation_custody_policy::{
    observation_capacity, observation_durable_problem, observation_lookup, observation_peer_owner,
    observation_peer_problem, observation_read_source, observation_remote_fallback, observation_single_proof, ObservationCapacity, ObservationLookupError,
    observation_control_fallback, observation_delivery, observation_owner_envelope,
    observation_public_replay, ObservationPublicReplay, ObservationRead,
};
use cma_conversation_service::observation_custody_policy::{
    observation_approval_one_answer,
    observation_control_fallback_rule,
    observation_public_reads_one_answer,
    observation_public_replay_rule,
};
use vstd::prelude::*;
use vstd::string::is_ascii_spec_bytes;

verus! {

pub fn check_observation_single_proof() {
    let absent = observation_single_proof(0);
    let single = observation_single_proof(1);
    let many = observation_single_proof(2);
    assert(!absent && single && !many); // checks observation_single_proof_rule with observation_custody_policy_client::check_observation_single_proof in observation_custody_policy::requires_exactly_one_received_peer_proof
}

pub fn check_observation_peer_owner() {
    proof {
        reveal_strlit("local");
        reveal_strlit("remote");
        reveal_strlit("agt-one");
        reveal_strlit("agt-two");
    }
    let owner = ("agt-one", "local", 42u64, 1u32);
    let same = observation_peer_owner(owner, owner, "local");
    let wrong_agent = observation_peer_owner(owner, ("agt-two", "local", 42u64, 1u32), "local");
    let wrong_epoch = observation_peer_owner(owner, ("agt-one", "local", 41u64, 1u32), "local");
    let wrong_protocol = observation_peer_owner(owner, ("agt-one", "local", 42u64, 2u32), "local");
    let remote = observation_peer_owner(owner, owner, "remote");
    assert(same && !wrong_agent && !wrong_epoch && !wrong_protocol && !remote); // checks observation_peer_owner_rule with observation_custody_policy_client::check_observation_peer_owner in observation_custody_policy::checks_exact_peer_custody_and_local_instance
}

pub fn check_observation_lookup(original: u64) {
    let selected = observation_lookup::<u64, ()>(Ok(Ok(original)), true);
    let fallback = observation_lookup::<u64, ()>(Err(()), true);
    let member = observation_lookup::<u64, ()>(Ok(Err(ObservationLookupError::MemberUnavailable)), false);
    let unavailable = observation_lookup::<u64, ()>(Ok(Err(ObservationLookupError::Dependency)), false);
    let deadline = observation_lookup::<u64, ()>(Err(()), false);
    assert((selected matches cma_conversation_service::observation_custody_policy::ObservationLookup::Destination(value) && value == original) && fallback is Durable && member is MemberUnavailable && unavailable is Unavailable && deadline is Deadline); // checks observation_lookup_rule with observation_custody_policy_client::check_observation_lookup in observation_custody_policy::keeps_success_snapshot_fallback_and_exact_refusal_precedence
}

pub fn check_observation_peer_problem() {
    proof { reveal_strlit("application/problem+json"); is_ascii_spec_bytes("application/problem+json"); }
    let mime = "application/problem+json".as_bytes();
    let applies = observation_peer_problem(503, Some(mime));
    let success = observation_peer_problem(200, Some(mime));
    let other = observation_peer_problem(503, None);
    assert(applies && !success && !other); // checks observation_peer_problem_rule with observation_custody_policy_client::check_observation_peer_problem in observation_custody_policy::matches_exact_status_and_media_type_before_reading
}

pub fn check_observation_durable_problem() {
    proof {
        reveal_strlit("agent_owner_unavailable");
        reveal_strlit("agent_owner_changed");
    }
    let exact = observation_durable_problem(Some("agent_owner_unavailable"));
    let other = observation_durable_problem(Some("agent_owner_changed"));
    let missing = observation_durable_problem(None);
    assert(exact && !other && !missing); // checks observation_durable_problem_rule with observation_custody_policy_client::check_observation_durable_problem in observation_custody_policy::only_the_established_owner_problem_falls_back
}

pub fn check_observation_capacity(original: u64) {
    let held = observation_capacity::<_, ()>(Ok(original), true);
    let fallback = observation_capacity::<u64, ()>(Err(()), true);
    let refused = observation_capacity::<u64, ()>(Err(()), false);
    assert((held matches ObservationCapacity::Reserved(permit) && permit == original) && fallback is Durable && refused is Refuse); // checks observation_capacity_rule with observation_custody_policy_client::check_observation_capacity in observation_custody_policy::keeps_the_original_reservation_and_exact_observer_fallback
}

pub fn check_observation_remote_fallback() {
    let both = observation_remote_fallback(true, true);
    let snapshot = observation_remote_fallback(true, false);
    let control = observation_remote_fallback(false, true);
    let neither = observation_remote_fallback(false, false);
    assert(both is Snapshot && snapshot is Snapshot && control is Control && neither is None); // checks observation_remote_fallback_rule with observation_custody_policy_client::check_observation_remote_fallback in observation_custody_policy::snapshot_precedes_control_fallback
}

pub fn check_observation_read_source(original: u64) {
    let public = observation_read_source(None::<u64>);
    let peer = observation_read_source(Some(original));
    assert(public is Public && peer is Peer); // checks observation_read_source_rule with observation_custody_policy_client::check_observation_read_source in observation_custody_policy::verified_peers_use_the_read_only_lookup
}

pub fn check_observation_delivery() {
    proof { reveal_strlit("local"); reveal_strlit("other"); }
    let local = observation_delivery("local", "local", ObservationRead::Peer);
    let remote_peer = observation_delivery("other", "local", ObservationRead::Peer);
    let remote_public = observation_delivery("other", "local", ObservationRead::Public);
    assert(local is Local && remote_peer is RefusePeer && remote_public is Forward); // checks observation_delivery_rule with observation_custody_policy_client::check_observation_delivery in observation_custody_policy::serves_exact_local_read_and_never_reforwards_a_peer
}

pub fn check_observation_owner_envelope() {
    let no_peer = observation_owner_envelope(None);
    let unrequested = observation_owner_envelope(Some(false));
    let requested = observation_owner_envelope(Some(true));
    assert(!no_peer && !unrequested && requested); // checks observation_owner_envelope_rule with observation_custody_policy_client::check_observation_owner_envelope in observation_custody_policy::acknowledges_only_a_verified_peer_request
}


pub fn check_observation_control_fallback() {
    let no_read = || -> (out: bool) requires false { true };
    let signed = observation_control_fallback(true, no_read);
    let approve = || -> (out: bool) ensures out { true };
    let ordinary = observation_control_fallback(false, approve);
    let approve = || -> (out: bool) ensures !out { false };
    let other = observation_control_fallback(false, approve);
    assert(!other); // checks observation_control_fallback_rule with observation_custody_policy_client::check_observation_control_fallback in observation_custody_policy::only_ordinary_approval_can_fall_back
    assert(!signed && ordinary);
}

pub fn check_observation_public_replay() {
    let finite = || -> (out: bool) ensures out { true };
    let no_read = || -> (out: bool) requires false { true };
    let replay = observation_public_replay(ObservationRead::Public, finite, no_read);
    let finite = || -> (out: bool) ensures !out { false };
    let personal = || -> (out: bool) ensures out { true };
    let submission = observation_public_replay(ObservationRead::Public, finite, personal);
    let finite = || -> (out: bool) requires false { true };
    let personal = || -> (out: bool) requires false { true };
    let peer = observation_public_replay(ObservationRead::Peer, finite, personal);
    assert(replay is Finite); // checks observation_public_replay_rule with observation_custody_policy_client::check_observation_public_replay in observation_custody_policy::public_replay_keeps_finite_personal_and_peer_paths_distinct
    assert(submission is PersonalSubmit && peer is Observe);
}


proof fn observation_control_fallback_has_one_result<R: FnOnce() -> bool>(
    peer_proof: bool, approve: R, first: bool, second: bool,
)
    requires
        observation_approval_one_answer(peer_proof, approve),
        observation_control_fallback_rule(peer_proof, approve, first),
        observation_control_fallback_rule(peer_proof, approve, second),
    ensures first == second,
{
}

proof fn observation_public_replay_has_one_result<F: FnOnce() -> bool, P: FnOnce() -> bool>(
    source: ObservationRead, finite: F, personal: P, first: ObservationPublicReplay, second: ObservationPublicReplay,
)
    requires
        observation_public_reads_one_answer(source, finite, personal),
        observation_public_replay_rule(source, finite, personal, first),
        observation_public_replay_rule(source, finite, personal, second),
    ensures first == second,
{
}
}

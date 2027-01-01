use cma_conversation_service::observation_custody_policy::{
    observation_capacity, observation_control_fallback, observation_delivery, observation_durable_problem, observation_lookup,
    observation_owner_envelope, observation_peer_owner, observation_peer_problem,
    observation_public_replay, observation_read_source, observation_remote_fallback, observation_single_proof,
    ObservationCapacity, ObservationDelivery, ObservationFallback, ObservationLookup,
    ObservationLookupError, ObservationPublicReplay, ObservationRead,
};

#[test]
fn requires_exactly_one_received_peer_proof() {
    assert!(!observation_single_proof(0));
    assert!(observation_single_proof(1));
    assert!(!observation_single_proof(2));
}

#[test]
fn checks_exact_peer_custody_and_local_instance() {
    let local = ("agt-one", "local", 42, 1);
    assert!(observation_peer_owner(local, local, "local"));
    assert!(!observation_peer_owner(local, local, "remote"));
    assert!(!observation_peer_owner(
        local,
        ("agt-two", "local", 42, 1),
        "local"
    ));
    assert!(!observation_peer_owner(
        local,
        ("agt-one", "remote", 42, 1),
        "local"
    ));
    assert!(!observation_peer_owner(
        local,
        ("agt-one", "local", 41, 1),
        "local"
    ));
    assert!(!observation_peer_owner(
        local,
        ("agt-one", "local", 42, 2),
        "local"
    ));
}

#[test]
fn keeps_success_snapshot_fallback_and_exact_refusal_precedence() {
    use ObservationLookup::*;

    assert_eq!(
        observation_lookup::<_, ()>(Ok(Ok(42)), true),
        Destination(42)
    );
    assert_eq!(observation_lookup::<u64, ()>(Err(()), true), Durable);
    assert_eq!(
        observation_lookup::<u64, ()>(Ok(Err(ObservationLookupError::Dependency)), true),
        Durable
    );
    assert_eq!(
        observation_lookup::<u64, ()>(Ok(Err(ObservationLookupError::Dependency)), false),
        Unavailable
    );
    assert_eq!(
        observation_lookup::<u64, ()>(Ok(Err(ObservationLookupError::MemberUnavailable)), false),
        MemberUnavailable
    );
    assert_eq!(observation_lookup::<u64, ()>(Err(()), false), Deadline);
}

#[test]
fn matches_exact_status_and_media_type_before_reading() {
    assert!(observation_peer_problem(
        503,
        Some(b"application/problem+json")
    ));
    assert!(!observation_peer_problem(
        500,
        Some(b"application/problem+json")
    ));
    assert!(!observation_peer_problem(
        503,
        Some(b"application/problem+json; charset=utf-8")
    ));
    assert!(!observation_peer_problem(503, None));
}

#[test]
fn only_the_established_owner_problem_falls_back() {
    assert!(observation_durable_problem(Some("agent_owner_unavailable")));
    assert!(!observation_durable_problem(Some("agent_owner_changed")));
    assert!(!observation_durable_problem(None));
}

#[test]
fn keeps_the_original_reservation_and_exact_observer_fallback() {
    use ObservationCapacity::*;
    assert_eq!(
        observation_capacity::<_, ()>(Ok("held"), true),
        Reserved("held")
    );
    assert_eq!(observation_capacity::<&str, ()>(Err(()), true), Durable);
    assert_eq!(observation_capacity::<&str, ()>(Err(()), false), Refuse);
}

#[test]
fn snapshot_precedes_control_fallback() {
    use ObservationFallback::*;
    assert_eq!(observation_remote_fallback(true, true), Snapshot);
    assert_eq!(observation_remote_fallback(true, false), Snapshot);
    assert_eq!(observation_remote_fallback(false, true), Control);
    assert_eq!(observation_remote_fallback(false, false), None);
}

#[test]
fn verified_peers_use_the_read_only_lookup() {
    assert_eq!(
        observation_read_source(Some("verified")),
        ObservationRead::Peer
    );
    assert_eq!(
        observation_read_source(None::<&str>),
        ObservationRead::Public
    );
}

#[test]
fn serves_exact_local_read_and_never_reforwards_a_peer() {
    use ObservationDelivery::*;
    assert_eq!(
        observation_delivery("here", "here", ObservationRead::Public),
        Local
    );
    assert_eq!(
        observation_delivery("here", "here", ObservationRead::Peer),
        Local
    );
    assert_eq!(
        observation_delivery("there", "here", ObservationRead::Peer),
        RefusePeer
    );
    assert_eq!(
        observation_delivery("there", "here", ObservationRead::Public),
        Forward
    );
}

#[test]
fn acknowledges_only_a_verified_peer_request() {
    assert!(observation_owner_envelope(Some(true)));
    assert!(!observation_owner_envelope(Some(false)));
    assert!(!observation_owner_envelope(None));
}


#[test]
fn only_ordinary_approval_can_fall_back() {
    assert!(observation_control_fallback(false, || true));
    assert!(!observation_control_fallback(false, || false));
    assert!(!observation_control_fallback(true, || panic!("peer must skip approval parsing")));
}

#[test]
fn public_replay_keeps_finite_personal_and_peer_paths_distinct() {
    assert_eq!(
        observation_public_replay(ObservationRead::Public, || true, || panic!("finite wins")),
        ObservationPublicReplay::Finite,
    );
    assert_eq!(
        observation_public_replay(ObservationRead::Public, || false, || true),
        ObservationPublicReplay::PersonalSubmit,
    );
    assert_eq!(
        observation_public_replay(ObservationRead::Public, || false, || false),
        ObservationPublicReplay::Observe,
    );
    assert_eq!(
        observation_public_replay(
            ObservationRead::Peer,
            || panic!("peer skips finite replay"),
            || panic!("peer skips personal submission"),
        ),
        ObservationPublicReplay::Observe,
    );
}

use cma_conversation_service::observation_route_policy::{
    observation_agent_id, observation_agent_leaf, observation_agent_source, observation_body_limit,
    observation_eligible, observation_personal_submit, observation_requires_caller,
    observation_resolved_agent, observation_response_read, observation_response_surface,
    observation_separator, observation_snapshot_fallback, observation_specific_read_error,
    observation_thread_id, observation_transfer_authority, ObservationAgentLeaf,
    ObservationAgentSource, ObservationResolvedAgent, ObservationResponseRead,
};

#[test]
fn finds_first_separator_at_or_after_start() {
    assert_eq!(observation_separator(b"a/b/", 0), Some(1));
    assert_eq!(observation_separator(b"a/b/", 2), Some(3));
    assert_eq!(observation_separator(b"a/b/", 4), None);
    assert_eq!(observation_separator(b"a/b/", usize::MAX), None);
}

#[test]
fn matches_only_the_original_response_reads() {
    use ObservationResponseRead::*;

    assert_eq!(observation_response_read(b"/api/v2/responses/id"), Snapshot);
    assert_eq!(
        observation_response_read(b"/api/v2/responses/id/events"),
        Events
    );
    assert_eq!(
        observation_response_read(b"/api/v2/responses/id/output"),
        Output
    );
    assert_eq!(
        observation_response_read(b"/api/v2/responses/id/events/"),
        Other
    );
    assert_eq!(
        observation_response_read(b"/api/v2/responses//output"),
        Other
    );
    assert_eq!(observation_response_read(b"/api/v2/responses/"), Other);
}

#[test]
fn keeps_agent_leaf_distinct_from_id_validation() {
    use ObservationAgentLeaf::*;

    assert_eq!(observation_agent_leaf(b"/api/v2/agents/id/events"), Events);
    assert_eq!(
        observation_agent_leaf(b"/api/v2/agents/id/responses"),
        Responses
    );
    assert_eq!(
        observation_agent_leaf(b"/api/v2/agents//responses"),
        Responses
    );
    assert_eq!(
        observation_agent_leaf(b"/api/v2/agents/id/part/events"),
        Other
    );
    assert_eq!(
        observation_agent_leaf(b"/api/v2/agents/id/responses/"),
        Other
    );
}

#[test]
fn requires_one_to_256_bytes_of_the_original_agent_alphabet() {
    assert!(observation_agent_id(b"Ag_1-x"));
    assert!(observation_agent_id(&[b'z'; 256]));
    assert!(!observation_agent_id(&[b'z'; 257]));
    assert!(!observation_agent_id(b""));
    assert!(!observation_agent_id(b"a/b"));
    assert!(!observation_agent_id("ä".as_bytes()));
}

#[test]
fn gates_only_responses_submission_on_binding() {
    assert!(observation_eligible("GET", b"/api/v1/agui/events", true));
    assert!(observation_eligible("POST", b"/api/v1/agui/run", true));
    assert!(observation_eligible("POST", b"/api/v2/responses", false));
    assert!(!observation_eligible("POST", b"/api/v2/responses", true));
    assert!(observation_eligible(
        "POST",
        b"/api/v2/agents/id/responses",
        false
    ));
    assert!(!observation_eligible(
        "POST",
        b"/api/v2/agents/id/responses",
        true
    ));
    assert!(observation_eligible(
        "GET",
        b"/api/v2/responses/id/events",
        true
    ));
    assert!(!observation_eligible(
        "HEAD",
        b"/api/v2/responses/id/events",
        true
    ));
    assert!(!observation_eligible(
        "GET",
        b"/api/v1/agui/events/extra",
        false
    ));
}

#[test]
fn allows_durable_fallback_only_for_peer_free_snapshot() {
    assert!(observation_snapshot_fallback(
        "GET",
        b"/api/v2/responses/id",
        false
    ));
    assert!(!observation_snapshot_fallback(
        "GET",
        b"/api/v2/responses/id",
        true
    ));
    assert!(!observation_snapshot_fallback(
        "GET",
        b"/api/v2/responses/id/events",
        false
    ));
    assert!(!observation_snapshot_fallback(
        "GET",
        b"/api/v2/responses//id",
        false
    ));
    assert!(!observation_snapshot_fallback(
        "POST",
        b"/api/v2/responses/id",
        false
    ));
}

#[test]
fn classifies_the_original_responses_family() {
    assert!(observation_response_surface(b"/api/v2/responses/x"));
    assert!(observation_response_surface(b"/api/v2/agents/id/responses"));
    assert!(!observation_response_surface(
        b"/api/v2/agents/id/responses/"
    ));
    assert!(!observation_response_surface(b""));
}

#[test]
fn selects_the_exact_agent_source_before_decoding() {
    use ObservationAgentSource::*;

    assert_eq!(
        observation_agent_source("POST", b"/api/v2/responses"),
        ResponsesBody
    );
    assert_eq!(
        observation_agent_source("POST", b"/api/v2/agents/id/responses"),
        AgentResponses
    );
    assert_eq!(
        observation_agent_source("GET", b"/api/v2/agents/id/responses"),
        AgentEvents
    );
    assert_eq!(
        observation_agent_source("POST", b"/api/v1/agui/run"),
        AguiBody
    );
    assert_eq!(
        observation_agent_source("GET", b"/api/v1/agui/events"),
        AguiQuery
    );
    assert_eq!(
        observation_agent_source("GET", b"/api/v2/agents/id/events"),
        AgentEvents
    );
}

#[test]
fn preserves_only_a_sole_decoded_thread() {
    assert_eq!(observation_thread_id(&["one"]), Some(&"one"));
    assert_eq!(observation_thread_id(&["one", "one"]), None);
    assert_eq!(observation_thread_id::<&str>(&[]), None);
}

#[test]
fn get_has_zero_body_allowance_and_others_keep_the_limit() {
    assert_eq!(observation_body_limit("GET", 8192), 0);
    assert_eq!(observation_body_limit("POST", 8192), 8192);
    assert_eq!(observation_body_limit("HEAD", 8192), 8192);
}

#[test]
fn only_get_with_events_suffix_transfers_authority() {
    assert!(observation_transfer_authority(
        "GET",
        b"/api/v2/responses/id/events"
    ));
    assert!(observation_transfer_authority(
        "GET",
        b"/api/v2/responses/events"
    ));
    assert!(!observation_transfer_authority(
        "POST",
        b"/api/v2/responses/id/events"
    ));
    assert!(!observation_transfer_authority(
        "GET",
        b"/api/v2/responses/id/events/"
    ));
    assert!(!observation_transfer_authority(
        "GET",
        b"/api/v2/responses/id"
    ));
}

#[test]
fn requires_caller_early_only_on_responses() {
    assert!(observation_requires_caller(b"/api/v2/responses/id", false));
    assert!(!observation_requires_caller(b"/api/v2/responses/id", true));
    assert!(!observation_requires_caller(b"/api/v1/agui/events", false));
}

#[test]
fn keeps_the_responses_get_read_refusal() {
    assert!(observation_specific_read_error(
        "GET",
        b"/api/v2/responses/id"
    ));
    assert!(!observation_specific_read_error(
        "POST",
        b"/api/v2/responses"
    ));
    assert!(!observation_specific_read_error(
        "GET",
        b"/api/v1/agui/events"
    ));
}

#[test]
fn keeps_only_personal_post_on_durable_path() {
    assert!(observation_personal_submit(
        "POST",
        b"/api/v2/responses",
        || true
    ));
    assert!(!observation_personal_submit(
        "POST",
        b"/api/v2/responses",
        || false
    ));
    assert!(!observation_personal_submit(
        "GET",
        b"/api/v2/responses/id",
        || panic!("a read must skip personal submission authority")
    ));
    assert!(!observation_personal_submit(
        "POST",
        b"/api/v1/agui/run",
        || panic!("an AGUI submission must skip personal Responses authority")
    ));
}

#[test]
fn retains_the_agent_and_original_failed_decode_exit() {
    use ObservationResolvedAgent::*;
    assert_eq!(
        observation_resolved_agent::<_, ()>(Ok("agt-id"), b"/api/v2/agents/id/events"),
        Agent("agt-id")
    );
    assert_eq!(
        observation_resolved_agent::<&str, ()>(Err(()), b"/api/v2/agents/id/events"),
        PublicHandler
    );
    assert_eq!(
        observation_resolved_agent::<&str, ()>(Err(()), b"/api/v1/agui/events"),
        Malformed
    );
}

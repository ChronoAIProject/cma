use cma_conversation_service::file_write::same_fragment;
use cma_conversation_service::observation_route_policy::{
    observation_agent_id, observation_agent_leaf, observation_agent_source, observation_body_limit,
    observation_eligible, observation_personal_submit, observation_requires_caller,
    observation_resolved_agent, observation_response_read, observation_response_surface,
    observation_separator, observation_snapshot_fallback, observation_specific_read_error, observation_thread_id,
    observation_transfer_authority,
};
use cma_conversation_service::observation_route_policy::{
    observation_personal_owner_one_answer,
    observation_personal_submit_rule,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_observation_separator() {
    let path: &[u8] = &[b'a', b'/', b'b', b'/'];
    let plain: &[u8] = &[b'a', b'b', b'c'];
    assert(path@[1] == 47 && path@[3] == 47);
    assert(path@[0] != 47 && path@[2] != 47);
    assert forall |i: int| 0 <= i < 3 implies #[trigger] plain@[i] != 47 by {};
    let first = observation_separator(path, 0);
    let later = observation_separator(path, 2);
    let absent = observation_separator(plain, 1);
    assert(first == Some(1) && later == Some(3) && absent is None); // checks observation_separator_rule with observation_route_policy_client::check_observation_separator in observation_route_policy::finds_first_separator_at_or_after_start
}

pub fn check_observation_response_read(path: &[u8])
    requires
        path@.len() == "/api/v2/responses/".spec_bytes().len() + 1 + "/events".spec_bytes().len(),
        same_fragment(path@, "/api/v2/responses/".spec_bytes(), 0),
        path@["/api/v2/responses/".spec_bytes().len() as int] == b'a',
        path@["/api/v2/responses/".spec_bytes().len() as int + 1] == b'/',
        same_fragment(path@, "/events".spec_bytes(), "/api/v2/responses/".spec_bytes().len() as int + 1),
{
    proof {
        reveal_strlit("/api/v2/responses/");
        is_ascii_spec_bytes("/api/v2/responses/");
        reveal_strlit("/events");
        is_ascii_spec_bytes("/events");
        reveal_strlit("/output");
        is_ascii_spec_bytes("/output");
        assert forall |i: int| "/api/v2/responses/".spec_bytes().len() <= i
            < "/api/v2/responses/".spec_bytes().len() + 1 implies #[trigger] path@[i] != 47 by {};
    }
    let events = observation_response_read(path);
    let empty = observation_response_read(&[]);
    assert(events is Events && empty is Other); // checks observation_response_read_rule with observation_route_policy_client::check_observation_response_read in observation_route_policy::matches_only_the_original_response_reads
}

pub fn check_observation_agent_leaf(path: &[u8])
    requires
        path@.len() == "/api/v2/agents/".spec_bytes().len() + "/responses".spec_bytes().len(),
        same_fragment(path@, "/api/v2/agents/".spec_bytes(), 0),
        path@["/api/v2/agents/".spec_bytes().len() as int] == b'/',
        same_fragment(path@, "/responses".spec_bytes(), "/api/v2/agents/".spec_bytes().len() as int),
{
    proof {
        reveal_strlit("/api/v2/agents/");
        is_ascii_spec_bytes("/api/v2/agents/");
        reveal_strlit("/events");
        is_ascii_spec_bytes("/events");
        reveal_strlit("/responses");
        is_ascii_spec_bytes("/responses");
    }
    let empty_component = observation_agent_leaf(path);
    let empty_path = observation_agent_leaf(&[]);
    assert(empty_component is Responses && empty_path is Other); // checks observation_agent_leaf_rule with observation_route_policy_client::check_observation_agent_leaf in observation_route_policy::keeps_agent_leaf_distinct_from_id_validation
}

pub fn check_observation_agent_id() {
    let good: &[u8] = &[b'a'];
    let bad: &[u8] = &[b'/'];
    assert(good@[0] == 97 && bad@[0] == 47);
    assert forall |i: int| 0 <= i < 1 implies #[trigger] good@[i] == 97 by {};
    let valid = observation_agent_id(good);
    let empty = observation_agent_id(&[]);
    let slash = observation_agent_id(bad);
    assert(valid && !empty && !slash); // checks observation_agent_id_rule with observation_route_policy_client::check_observation_agent_id in observation_route_policy::requires_one_to_256_bytes_of_the_original_agent_alphabet
}

pub fn check_observation_eligible() {
    proof {
        reveal_strlit("/api/v1/agui/run");
        is_ascii_spec_bytes("/api/v1/agui/run");
        reveal_strlit("/api/v2/agents/");
        is_ascii_spec_bytes("/api/v2/agents/");
        reveal_strlit("/api/v2/responses");
        is_ascii_spec_bytes("/api/v2/responses");
        reveal_strlit("/api/v2/responses/");
        is_ascii_spec_bytes("/api/v2/responses/");
        reveal_strlit("/api/v2/responses/a/events");
        is_ascii_spec_bytes("/api/v2/responses/a/events");
        reveal_strlit("/events");
        is_ascii_spec_bytes("/events");
        reveal_strlit("/output");
        is_ascii_spec_bytes("/output");
        reveal_strlit("/responses");
        is_ascii_spec_bytes("/responses");
    }
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("HEAD");
    }
    let allowed_submit = observation_eligible("POST", "/api/v2/responses".as_bytes(), false);
    let refused_binding = observation_eligible("POST", "/api/v2/responses".as_bytes(), true);
    let allowed_agui = observation_eligible("POST", "/api/v1/agui/run".as_bytes(), true);
    let allowed_read = observation_eligible("GET", "/api/v2/responses/a/events".as_bytes(), true);
    let wrong_method = observation_eligible("HEAD", "/api/v2/responses/a/events".as_bytes(), true);
    assert(allowed_submit && !refused_binding && allowed_agui && allowed_read && !wrong_method); // checks observation_eligible_rule with observation_route_policy_client::check_observation_eligible in observation_route_policy::gates_only_responses_submission_on_binding
}

pub fn check_observation_snapshot_fallback() {
    proof {
        reveal_strlit("/api/v2/responses/");
        is_ascii_spec_bytes("/api/v2/responses/");
        reveal_strlit("/api/v2/responses/a");
        is_ascii_spec_bytes("/api/v2/responses/a");
        reveal_strlit("/api/v2/responses/a/events");
        is_ascii_spec_bytes("/api/v2/responses/a/events");
        reveal_strlit("/events");
        is_ascii_spec_bytes("/events");
        reveal_strlit("/output");
        is_ascii_spec_bytes("/output");
    }
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
    }
    let local = observation_snapshot_fallback("GET", "/api/v2/responses/a".as_bytes(), false);
    let peer = observation_snapshot_fallback("GET", "/api/v2/responses/a".as_bytes(), true);
    let stream = observation_snapshot_fallback("GET", "/api/v2/responses/a/events".as_bytes(), false);
    let submit = observation_snapshot_fallback("POST", "/api/v2/responses/a".as_bytes(), false);
    assert(local && !peer && !stream && !submit); // checks observation_snapshot_fallback_rule with observation_route_policy_client::check_observation_snapshot_fallback in observation_route_policy::allows_durable_fallback_only_for_peer_free_snapshot
}

pub fn check_observation_response_surface(nested: &[u8])
    requires same_fragment(nested@, "/responses".spec_bytes(), nested@.len() - "/responses".spec_bytes().len()),
{
    proof {
        reveal_strlit("/api/v2/responses");
        is_ascii_spec_bytes("/api/v2/responses");
        reveal_strlit("/responses");
        is_ascii_spec_bytes("/responses");
    }
    let prefix = observation_response_surface("/api/v2/responses".as_bytes());
    let suffix = observation_response_surface(nested);
    let empty = observation_response_surface(&[]);
    assert(prefix && suffix && !empty); // checks observation_response_surface_rule with observation_route_policy_client::check_observation_response_surface in observation_route_policy::classifies_the_original_responses_family
}

pub fn check_observation_agent_source(nested: &[u8])
    requires
        nested@.len() != "/api/v2/responses".spec_bytes().len(),
        same_fragment(nested@, "/responses".spec_bytes(), nested@.len() - "/responses".spec_bytes().len()),
{
    proof {
        reveal_strlit("POST");
        reveal_strlit("GET");
        reveal_strlit("/api/v2/responses");
        is_ascii_spec_bytes("/api/v2/responses");
        reveal_strlit("/responses");
        is_ascii_spec_bytes("/responses");
        reveal_strlit("/api/v1/agui/run");
        is_ascii_spec_bytes("/api/v1/agui/run");
        reveal_strlit("/api/v1/agui/events");
        is_ascii_spec_bytes("/api/v1/agui/events");
    }
    let exact = observation_agent_source("POST", "/api/v2/responses".as_bytes());
    let response = observation_agent_source("POST", nested);
    let unrelated = observation_agent_source("GET", &[]);
    assert(exact is ResponsesBody && response is AgentResponses && unrelated is AgentEvents); // checks observation_agent_source_rule with observation_route_policy_client::check_observation_agent_source in observation_route_policy::selects_the_exact_agent_source_before_decoding
}

pub fn check_observation_thread_id(threads: &[u64]) {
    let one = observation_thread_id(&[42u64]);
    let none = observation_thread_id::<u64>(&[]);
    let many = observation_thread_id(&[17u64, 42u64]);
    let original = observation_thread_id(threads);
    assert((one matches Some(value) && *value == 42) && none is None && many is None && (original matches Some(id) ==> threads@.len() == 1 && *id == threads@[0])); // checks observation_thread_id_rule with observation_route_policy_client::check_observation_thread_id in observation_route_policy::preserves_only_a_sole_decoded_thread
}

pub fn check_observation_body_limit(installed: usize) {
    proof { reveal_strlit("GET"); reveal_strlit("POST"); }
    let read = observation_body_limit("GET", 4096);
    let submit = observation_body_limit("POST", 4096);
    let arbitrary_submit = observation_body_limit("POST", installed);
    assert(read == 0 && submit == 4096 && arbitrary_submit == installed); // checks observation_body_limit_rule with observation_route_policy_client::check_observation_body_limit in observation_route_policy::get_has_zero_body_allowance_and_others_keep_the_limit
}

pub fn check_observation_transfer_authority(path: &[u8])
    requires same_fragment(path@, "/events".spec_bytes(), path@.len() - "/events".spec_bytes().len()),
{
    proof { reveal_strlit("GET"); reveal_strlit("POST"); reveal_strlit("/events"); is_ascii_spec_bytes("/events"); }
    let eligible = observation_transfer_authority("GET", path);
    let post = observation_transfer_authority("POST", path);
    let missing = observation_transfer_authority("GET", &[]);
    assert(eligible && !post && !missing); // checks observation_transfer_authority_rule with observation_route_policy_client::check_observation_transfer_authority in observation_route_policy::only_get_with_events_suffix_transfers_authority
}

pub fn check_observation_requires_caller() {
    proof { reveal_strlit("/api/v2/responses"); is_ascii_spec_bytes("/api/v2/responses"); }
    let path = "/api/v2/responses".as_bytes();
    let missing = observation_requires_caller(path, false);
    let present = observation_requires_caller(path, true);
    assert(missing && !present); // checks observation_requires_caller_rule with observation_route_policy_client::check_observation_requires_caller in observation_route_policy::requires_caller_early_only_on_responses
}

pub fn check_observation_specific_read_error() {
    proof {
        reveal_strlit("GET"); reveal_strlit("POST");
        reveal_strlit("/api/v2/responses"); is_ascii_spec_bytes("/api/v2/responses");
    }
    let path = "/api/v2/responses".as_bytes();
    let read = observation_specific_read_error("GET", path);
    let write = observation_specific_read_error("POST", path);
    assert(read && !write); // checks observation_specific_read_error_rule with observation_route_policy_client::check_observation_specific_read_error in observation_route_policy::keeps_the_responses_get_read_refusal
}

pub fn check_observation_personal_submit() {
    proof {
        reveal_strlit("GET"); reveal_strlit("POST");
        reveal_strlit("/api/v2/responses"); is_ascii_spec_bytes("/api/v2/responses");
    }
    let path = "/api/v2/responses".as_bytes();
    let personal = || -> (out: bool) ensures out { true };
    let owner = observation_personal_submit("POST", path, personal);
    let personal = || -> (out: bool) ensures !out { false };
    let shared = observation_personal_submit("POST", path, personal);
    let no_read = || -> (out: bool) requires false { true };
    let read = observation_personal_submit("GET", path, no_read);
    assert(owner && !shared && !read); // checks observation_personal_submit_rule with observation_route_policy_client::check_observation_personal_submit in observation_route_policy::keeps_only_personal_post_on_durable_path
}

pub fn check_observation_resolved_agent(original: u64) {
    proof { reveal_strlit("/api/v2/"); is_ascii_spec_bytes("/api/v2/"); }
    let path = "/api/v2/".as_bytes();
    let decoded = observation_resolved_agent::<_, ()>(Ok(original), path);
    let public = observation_resolved_agent::<u64, ()>(Err(()), path);
    let malformed = observation_resolved_agent::<u64, ()>(Err(()), &[]);
    assert((decoded matches cma_conversation_service::observation_route_policy::ObservationResolvedAgent::Agent(value) && value == original) && public is PublicHandler && malformed is Malformed); // checks observation_resolved_agent_rule with observation_route_policy_client::check_observation_resolved_agent in observation_route_policy::retains_the_agent_and_original_failed_decode_exit
}


proof fn observation_personal_submit_has_one_result<R: FnOnce() -> bool>(
    method: &str, path: &[u8], read: R, first: bool, second: bool,
)
    requires
        observation_personal_owner_one_answer(method, path, read),
        observation_personal_submit_rule(method, path, read, first),
        observation_personal_submit_rule(method, path, read, second),
    ensures first == second,
{
}
}

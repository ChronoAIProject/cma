use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

use crate::file_write::same_fragment;

verus! {

pub open spec fn observation_separator_rule(path: &[u8], start: usize, separator: Option<usize>) -> bool {
    match separator {
        Some(at) => start <= at < path@.len() && path@[at as int] == 47
            && observation_component(path@, start as int, at as int),
        None => forall|i: int| start <= i < path@.len() ==> #[trigger] path@[i] != 47,
    }
}

pub open spec fn observation_component(path: Seq<u8>, start: int, end: int) -> bool {
    0 <= start <= end <= path.len()
        && forall|i: int| start <= i < end ==> #[trigger] path[i] != 47
}

pub open spec fn observation_path_leaf(
    path: Seq<u8>, prefix: Seq<u8>, leaf: Seq<u8>, minimum_component_bytes: int,
) -> bool {
    let offset = path.len() - leaf.len();
    prefix.len() + minimum_component_bytes <= offset < path.len()
        && path[offset] == 47
        && same_fragment(path, prefix, 0)
        && same_fragment(path, leaf, offset)
        && observation_component(path, prefix.len() as int, offset)
}

pub open spec fn observation_response_read_rule(path: &[u8], route: ObservationResponseRead) -> bool {
    let root = "/api/v2/responses/".spec_bytes();
    let snapshot = root.len() < path@.len() && same_fragment(path@, root, 0)
        && observation_component(path@, root.len() as int, path@.len() as int);
    let events = observation_path_leaf(path@, root, "/events".spec_bytes(), 1);
    let output = !events && observation_path_leaf(path@, root, "/output".spec_bytes(), 1);
    &&& ((route is Snapshot) <==> snapshot)
    &&& ((route is Events) <==> events)
    &&& ((route is Output) <==> output)
}

pub open spec fn observation_agent_leaf_rule(path: &[u8], route: ObservationAgentLeaf) -> bool {
    let root = "/api/v2/agents/".spec_bytes();
    let events = observation_path_leaf(path@, root, "/events".spec_bytes(), 0);
    let responses = observation_path_leaf(path@, root, "/responses".spec_bytes(), 0);
    &&& ((route is Events) <==> events)
    &&& ((route is Responses) <==> responses)
}

pub open spec fn observation_agent_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn observation_agent_id_rule(id: &[u8], valid: bool) -> bool {
    valid <==> 1 <= id@.len() <= 256
        && forall|i: int| 0 <= i < id@.len() ==> observation_agent_byte(#[trigger] id@[i])
}

pub open spec fn exact_observation_path(path: Seq<u8>, expected: Seq<u8>) -> bool {
    path.len() == expected.len() && same_fragment(path, expected, 0)
}

pub open spec fn observation_eligible_rule(method: &str, path: &[u8], binding: bool, eligible: bool) -> bool {
    let agui_events = exact_observation_path(path@, "/api/v1/agui/events".spec_bytes());
    let read = !observation_response_read_rule(path, ObservationResponseRead::Other)
        || observation_agent_leaf_rule(path, ObservationAgentLeaf::Events);
    let agui_run = exact_observation_path(path@, "/api/v1/agui/run".spec_bytes());
    let submit = exact_observation_path(path@, "/api/v2/responses".spec_bytes())
        || observation_agent_leaf_rule(path, ObservationAgentLeaf::Responses);
    eligible <==> (method@ == "GET"@ && (agui_events || read))
        || (method@ == "POST"@ && (agui_run || (!binding && submit)))
}

pub open spec fn observation_snapshot_fallback_rule(
    method: &str, path: &[u8], peer_proof: bool, fallback: bool,
) -> bool {
    fallback <==> !peer_proof && method@ == "GET"@
        && observation_response_read_rule(path, ObservationResponseRead::Snapshot)
}

pub open spec fn observation_path_ends(path: Seq<u8>, suffix: Seq<u8>) -> bool {
    same_fragment(path, suffix, path.len() - suffix.len())
}

pub open spec fn observation_response_surface_rule(path: &[u8], selected: bool) -> bool {
    selected <==> same_fragment(path@, "/api/v2/responses".spec_bytes(), 0)
        || observation_path_ends(path@, "/responses".spec_bytes())
}

pub open spec fn observation_agent_source_rule(method: &str, path: &[u8], source: ObservationAgentSource) -> bool {
    let submission = exact_observation_path(path@, "/api/v2/responses".spec_bytes());
    let response_tail = method@ == "POST"@ && observation_path_ends(path@, "/responses".spec_bytes());
    let agui_run = exact_observation_path(path@, "/api/v1/agui/run".spec_bytes());
    let agui_events = exact_observation_path(path@, "/api/v1/agui/events".spec_bytes());
    match source {
        ObservationAgentSource::ResponsesBody => submission,
        ObservationAgentSource::AgentResponses => !submission && response_tail,
        ObservationAgentSource::AguiBody => !submission && !response_tail && agui_run,
        ObservationAgentSource::AguiQuery => !submission && !response_tail && !agui_run && agui_events,
        ObservationAgentSource::AgentEvents => !submission && !response_tail && !agui_run && !agui_events,
    }
}

pub open spec fn observation_thread_id_rule<T>(threads: &[T], thread: Option<&T>) -> bool {
    match thread {
        Some(selected) => threads@.len() == 1 && *selected == threads@[0],
        None => threads@.len() != 1,
    }
}

pub open spec fn observation_body_limit_rule(method: &str, installed: usize, limit: usize) -> bool {
    limit == if method@ == "GET"@ { 0 } else { installed }
}

pub open spec fn observation_transfer_authority_rule(method: &str, path: &[u8], transfer: bool) -> bool {
    transfer <==> method@ == "GET"@ && observation_path_ends(path@, "/events".spec_bytes())
}

pub open spec fn observation_requires_caller_rule(path: &[u8], caller: bool, refuse: bool) -> bool {
    refuse <==> observation_response_surface_rule(path, true) && !caller
}

pub open spec fn observation_specific_read_error_rule(method: &str, path: &[u8], specific: bool) -> bool {
    specific <==> method@ == "GET"@ && observation_response_surface_rule(path, true)
}

pub open spec fn observation_personal_candidate(method: &str, path: &[u8]) -> bool {
    method@ == "POST"@ && observation_response_surface_rule(path, true)
}

#[verifier::prophetic]
pub open spec fn observation_personal_submit_rule<R: FnOnce() -> bool>(
    method: &str, path: &[u8], read_personal: R, durable: bool,
) -> bool {
    if observation_personal_candidate(method, path) {
        read_personal.ensures((), durable)
    } else {
        !durable
    }
}

pub open spec fn observation_resolved_agent_rule<T, Error>(
    decoded: &Result<T, Error>, path: &[u8], target: &ObservationResolvedAgent<T>,
) -> bool {
    let public = same_fragment(path@, "/api/v2/".spec_bytes(), 0);
    match target {
        ObservationResolvedAgent::Agent(selected) => decoded matches Ok(original) && selected == original,
        ObservationResolvedAgent::PublicHandler => decoded is Err && public,
        ObservationResolvedAgent::Malformed => decoded is Err && !public,
    }
}


#[verifier::prophetic]
pub open spec fn observation_personal_owner_one_answer<R: FnOnce() -> bool>(
    method: &str, path: &[u8], read: R,
) -> bool {
    observation_personal_candidate(method, path) ==> {
        &&& read.requires(())
        &&& read.ensures((), true) != read.ensures((), false)
    }
}
}
